//! Shared HTTP plumbing for GitHub and Gitee providers.
//! Mirrors `gitnest/providers/base.py`.

use std::collections::HashSet;
use std::error::Error as StdError;
use std::sync::RwLock;
use std::time::Duration;

use reqwest::blocking::{Client, Response};
use reqwest::{redirect::Policy, Method};
use serde_json::Value;
use url::form_urlencoded::Serializer;

use crate::images::{is_image_path, safe_remote_path};

#[derive(Debug, Clone)]
pub struct ProviderError {
    pub message: String,
    pub status_code: Option<u16>,
}

impl ProviderError {
    pub fn new(message: impl Into<String>, status_code: Option<u16>) -> Self {
        Self {
            message: message.into(),
            status_code,
        }
    }
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ProviderError {}

#[derive(Debug, Clone)]
pub struct RemoteFile {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub sha: Option<String>,
    pub download_url: Option<String>,
    pub kind: String,
}

pub const RETRYABLE_STATUSES: [u16; 5] = [429, 500, 502, 503, 504];
pub const MAX_REQUEST_ATTEMPTS: usize = 4;

/// `urllib.parse.quote` compatible encoding (space becomes %20, not '+').
pub fn py_quote(input: &str, safe_slash: bool) -> String {
    let mut out = String::new();
    for &byte in input.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (safe_slash && byte == b'/');
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

fn form_encode(form: &[(String, String)]) -> String {
    let mut serializer = Serializer::new(String::new());
    for (key, value) in form {
        serializer.append_pair(key, value);
    }
    serializer.finish()
}

/// Application-level HTTP proxy, set once at startup from the saved settings
/// and re-applied when the user edits it. Integration tests never set it, so
/// they stay hermetic against the developer's real settings database. When
/// unset, reqwest falls back to the standard environment-variable proxies.
static APP_PROXY: RwLock<Option<String>> = RwLock::new(None);

/// Apply the saved proxy setting (`None` or blank clears it).
pub fn set_app_proxy(value: Option<String>) {
    let value = value.filter(|v| !v.trim().is_empty());
    if let Ok(mut slot) = APP_PROXY.write() {
        *slot = value;
    }
}

pub fn new_client() -> Result<Client, ProviderError> {
    let mut builder = Client::builder()
        // GitHub rejects requests without a User-Agent with HTTP 403
        // ("Request forbidden by administrative rules"). Python's httpx
        // sends one automatically; reqwest does not, so set it explicitly.
        .user_agent(concat!("pixharbor/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .redirect(Policy::limited(10));
    if let Ok(proxy) = APP_PROXY.read() {
        if let Some(url) = proxy.as_ref() {
            let url = url.trim();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(ProviderError::new(
                    "代理地址无效：需要以 http:// 或 https:// 开头（例如 http://127.0.0.1:7890）",
                    None,
                ));
            }
            let proxy = reqwest::Proxy::all(url)
                .map_err(|e| ProviderError::new(format!("代理地址无效：{}", e), None))?;
            builder = builder.proxy(proxy);
        }
    }
    builder
        .build()
        .map_err(|e| ProviderError::new(format!("无法创建 HTTP 客户端：{}", e), None))
}

/// A flat request description keeps the retry loop shared between providers.
pub struct RequestSpec<'a> {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(&'a str, String)>,
    pub query: Vec<(&'a str, String)>,
    pub json: Option<Value>,
    pub form: Option<Vec<(String, String)>>,
    /// Pre-serialized body for large binary uploads: avoids materializing a
    /// second base64 String inside a serde_json::Value tree.
    pub raw_body: Option<std::sync::Arc<Vec<u8>>>,
    /// Per-request timeout override. Uploads of large camera photos through a
    /// slow proxy need far more than the default 60s, so `put_file` sets this.
    pub timeout: Option<Duration>,
}

impl<'a> RequestSpec<'a> {
    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            query: Vec::new(),
            json: None,
            form: None,
            raw_body: None,
            timeout: None,
        }
    }
}

/// Flatten a reqwest error into one actionable line, including the underlying
/// cause (timeout / proxy refused / connection reset) that the top-level
/// "error sending request for url" message hides.
fn describe_transport_error(error: &reqwest::Error) -> String {
    let mut chain = vec![error.to_string()];
    let mut source: Option<&dyn StdError> = error.source();
    while let Some(inner) = source {
        chain.push(inner.to_string());
        source = inner.source();
    }
    let joined = chain.join("；");
    let hint = if joined.contains("timed out") || joined.contains("timeout") {
        "请求超时，请检查网络或代理节点是否可用，稍后重试"
    } else if joined.contains("proxy") {
        "代理连接失败，请检查代理（Clash 等）是否正在运行"
    } else if joined.contains("tls") || joined.contains("certificate") {
        "TLS 握手失败，请检查代理的证书设置"
    } else {
        "网络请求失败，请检查网络或代理设置"
    };
    format!("{}（{}）", joined, hint)
}

/// Retry transient upstream/proxy failures with exponential backoff.
/// 4xx errors are never retried; a fresh client is used after every retry so
/// stale keep-alive sockets cannot poison the next attempt.
pub fn request_with_retry(
    client: &mut Client,
    spec: &RequestSpec<'_>,
    reconnect: &mut dyn FnMut() -> Client,
) -> Result<Response, ProviderError> {
    let mut last_error = "请求失败".to_string();
    for attempt in 0..MAX_REQUEST_ATTEMPTS {
        let mut builder = client.request(spec.method.clone(), &spec.url);
        if let Some(timeout) = spec.timeout {
            builder = builder.timeout(timeout);
        }
        for (key, value) in &spec.headers {
            builder = builder.header(*key, value.clone());
        }
        for (key, value) in &spec.query {
            builder = builder.query(&[(*key, value.as_str())]);
        }
        if let Some(body) = &spec.json {
            builder = builder.json(body);
        }
        if let Some(form) = &spec.form {
            builder = builder
                .header("content-type", "application/x-www-form-urlencoded")
                .body(form_encode(form));
        }
        if let Some(body) = &spec.raw_body {
            // Arc clone is O(1); reqwest accepts Vec<u8> via Into<Body>.
            builder = builder
                .header("content-type", "application/json")
                .body((**body).clone());
        }

        match builder.send() {
            Ok(response) => {
                let status = response.status().as_u16();
                let retry_after = parse_retry_after(response.headers().get("retry-after"));
                let remaining_zero = response
                    .headers()
                    .get("x-ratelimit-remaining")
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.trim() == "0")
                    .unwrap_or(false);
                let reset_wait = if remaining_zero {
                    response
                        .headers()
                        .get("x-ratelimit-reset")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .and_then(|reset| {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .ok()
                                .map(|d| d.as_secs());
                            now.map(|now| reset.saturating_sub(now))
                        })
                } else {
                    None
                };
                let rate_limited = remaining_zero || status == 429;
                if !RETRYABLE_STATUSES.contains(&status) && !rate_limited {
                    return Ok(response);
                }
                last_error = if rate_limited {
                    let wait = retry_after.or(reset_wait);
                    match wait {
                        Some(secs) if secs > 0 => format!(
                            "API 速率限制（HTTP {}），约 {} 分钟后恢复（{} 秒）",
                            status,
                            (secs + 59) / 60,
                            secs
                        ),
                        _ => format!("API 速率限制（HTTP {}），请稍后重试", status),
                    }
                } else {
                    format!("HTTP {}", status)
                };
                // A hard quota limit cannot be fixed by immediate retries:
                // surface the wait time right away instead of blocking the UI
                // thread for minutes on four doomed retries.
                if rate_limited {
                    log::warn!("{}：{}", spec.url, last_error);
                    return Err(ProviderError::new(last_error, Some(status)));
                }
                if attempt + 1 < MAX_REQUEST_ATTEMPTS {
                    let millis = (500.0 * 2f64.powi(attempt as i32)).min(4000.0) as u64;
                    log::warn!(
                        "请求 {} 失败（{}），{} ms 后重试（第 {}/{} 次）",
                        spec.url,
                        last_error,
                        millis,
                        attempt + 1,
                        MAX_REQUEST_ATTEMPTS - 1
                    );
                    std::thread::sleep(Duration::from_millis(millis));
                    *client = reconnect();
                }
                continue;
            }
            Err(error) => {
                last_error = describe_transport_error(&error);
            }
        }

        if attempt + 1 < MAX_REQUEST_ATTEMPTS {
            let millis = (500.0 * 2f64.powi(attempt as i32)).min(4000.0) as u64;
            log::warn!(
                "请求 {} 失败（{}），{} ms 后重试（第 {}/{} 次）",
                spec.url,
                last_error,
                millis,
                attempt + 1,
                MAX_REQUEST_ATTEMPTS - 1
            );
            std::thread::sleep(Duration::from_millis(millis));
            *client = reconnect();
        }
    }
    Err(ProviderError::new(last_error, None))
}

/// Parse the standard HTTP `Retry-After` header (delta-seconds only).
#[allow(dead_code)]
fn parse_retry_after(value: Option<&reqwest::header::HeaderValue>) -> Option<u64> {
    value
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
}

pub trait GitProvider: Send {
    fn list_path(&mut self, path: &str) -> Result<Vec<RemoteFile>, ProviderError>;
    fn get_file(&mut self, path: &str) -> Result<(Vec<u8>, Option<String>), ProviderError>;

    /// Return only the remote file's SHA without downloading its bytes.
    /// Used by the upload conflict checks: for files larger than 1 MB the
    /// contents API omits `content` and `get_file` would fetch the whole
    /// raw file via `download_url` just to read the SHA that the JSON
    /// header already carries. A 404 maps to `status_code == Some(404)`
    /// exactly like `get_file`.
    fn get_file_sha(&mut self, path: &str) -> Result<Option<String>, ProviderError>;

    // ----- Git Data API: batch commits (many files, one commit) -----

    /// Branch head as `(commit sha, tree sha)`.
    fn get_branch_head(&mut self, branch: &str) -> Result<(String, String), ProviderError>;

    /// Create a blob for binary content and return its sha. Blob creation is
    /// invisible until a commit references it, so failures here surface before
    /// anything lands in the repository.
    fn create_blob(&mut self, content: &[u8]) -> Result<String, ProviderError>;

    /// Create a tree on top of `base_tree` from `(path, blob sha)` entries.
    /// Entries whose paths do not appear here are inherited from the base.
    fn create_tree(
        &mut self,
        base_tree: &str,
        entries: &[(String, String)],
    ) -> Result<String, ProviderError>;

    /// Create a commit on `tree` with the single parent, returning its sha.
    fn create_commit(
        &mut self,
        tree: &str,
        parent: &str,
        message: &str,
    ) -> Result<String, ProviderError>;

    /// Fast-forward the branch ref to `commit` (non-forced: a concurrent push
    /// is rejected so the caller can retry from a fresh head).
    fn update_ref(&mut self, branch: &str, commit: &str) -> Result<(), ProviderError>;

    fn put_file(
        &mut self,
        path: &str,
        content: &[u8],
        message: &str,
        sha: Option<&str>,
    ) -> Result<Value, ProviderError>;
    fn test_connection(&mut self) -> Result<(), ProviderError>;
    fn reset_connection(&mut self) -> Client {
        match new_client() {
            Ok(client) => client,
            Err(_) => new_client().expect("client creation must succeed"),
        }
    }

    /// Walk the repository tree under `base_path` and collect image files.
    fn list_images(&mut self, base_path: &str) -> Result<Vec<RemoteFile>, ProviderError> {
        let root = if base_path.trim_matches('/').is_empty() {
            String::new()
        } else {
            safe_remote_path(base_path).map_err(|e| ProviderError::new(e.0, None))?
        };
        let mut pending = vec![root.clone()];
        let mut found: Vec<RemoteFile> = Vec::new();
        let mut visited: HashSet<String> = HashSet::new();
        while let Some(current) = pending.pop() {
            if !visited.insert(current.clone()) {
                continue;
            }
            let children = match self.list_path(&current) {
                Ok(children) => children,
                Err(error) if error.status_code == Some(404) && current == root => continue,
                Err(error) => return Err(error),
            };
            for item in children {
                if item.kind == "dir" {
                    pending.push(item.path);
                } else if is_image_path(&item.path) {
                    found.push(item);
                }
            }
        }
        found.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
        Ok(found)
    }
}

/// Append standard base64 directly into `out` (no intermediate String).
fn append_base64(input: &[u8], out: &mut Vec<u8>) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize]);
        out.push(TABLE[((triple >> 12) & 63) as usize]);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 63) as usize] } else { b'=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 63) as usize] } else { b'=' });
    }
}

/// Build a compact JSON object body with one base64-encoded binary field,
/// avoiding an intermediate base64 `String` and a `serde_json::Value` tree.
/// For a 29 MB photo this removes ~39 MB of peak heap allocations.
/// `fields` are `(key, value)` pairs where `value` is raw JSON (e.g. `"main"`);
/// `base64_field` is inserted in place of the sentinel key `"__BASE64__"`.
pub(crate) fn json_with_base64(
    fields: &[(&str, &str)],
    base64_field: &str,
    content: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len().div_ceil(3) * 4 + 256);
    out.push(b'{');
    for (index, (key, json_value)) in fields.iter().enumerate() {
        if index > 0 { out.push(b','); }
        let out_key = if *key == "__BASE64__" { base64_field } else { key };
        out.extend_from_slice(serde_json::to_string(out_key).unwrap().as_bytes());
        out.push(b':');
        if *key == "__BASE64__" {
            out.push(b'"');
            append_base64(content, &mut out);
            out.push(b'"');
        } else {
            out.extend_from_slice(json_value.as_bytes());
        }
    }
    out.push(b'}');
    out
}

#[cfg(test)]
mod tests {
    use super::json_with_base64;
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine};

    #[test]
    fn blob_body_has_actual_content_field_and_valid_base64() {
        let bytes = b"\x00\xFF\x10hello world";
        let body = json_with_base64(
            &[("__BASE64__", ""), ("encoding", "\"base64\"")],
            "content",
            bytes,
        );
        let value: serde_json::Value = serde_json::from_slice(&body).expect("valid JSON");
        assert_eq!(value["encoding"], "base64");
        let encoded = value["content"].as_str().expect("content field present");
        assert_eq!(BASE64.decode(encoded).unwrap(), bytes);
        assert!(value.get("__BASE64__").is_none(), "placeholder must not leak");
    }

    #[test]
    fn contents_body_has_all_fields() {
        let body = json_with_base64(
            &[
                ("message", "\"add photo\""),
                ("__BASE64__", ""),
                ("branch", "\"main\""),
                ("sha", "\"oldsha\""),
            ],
            "content",
            b"PNG-BYTES",
        );
        let value: serde_json::Value = serde_json::from_slice(&body).expect("valid JSON");
        assert_eq!(value["message"], "add photo");
        assert_eq!(value["branch"], "main");
        assert_eq!(value["sha"], "oldsha");
        assert_eq!(BASE64.decode(value["content"].as_str().unwrap()).unwrap(), b"PNG-BYTES");
    }

    #[test]
    fn empty_content_is_valid() {
        let body = json_with_base64(&[("__BASE64__", "")], "content", b"");
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["content"], "");
    }
}
