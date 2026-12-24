//! GitHub Contents API adapter. Mirrors `gitnest/providers/github.py`.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use reqwest::blocking::{Client, Response};
use reqwest::Method;
use serde_json::Value;

use super::base::{
    new_client, py_quote, request_with_retry, GitProvider, ProviderError, RemoteFile, RequestSpec,
};

/// Base URL of the GitHub REST API. Overridable so GitHub Enterprise and
/// integration tests against a local mock server can be pointed at another host.
pub fn api_base() -> String {
    std::env::var("PIXHARBOR_GITHUB_API").unwrap_or_else(|_| "https://api.github.com".to_string())
}

pub struct GitHubProvider {
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub token: String,
    pub client: Client,
}

impl GitHubProvider {
    pub fn new(owner: &str, repo: &str, branch: &str, token: &str) -> Result<Self, ProviderError> {
        Ok(Self {
            owner: owner.to_string(),
            repo: repo.to_string(),
            branch: branch.to_string(),
            token: token.to_string(),
            client: new_client()?,
        })
    }

    fn request(&mut self, mut spec: RequestSpec<'_>) -> Result<Response, ProviderError> {
        let token = self.token.clone();
        spec.headers.push(("Accept", "application/vnd.github+json".to_string()));
        spec.headers.push(("X-GitHub-Api-Version", "2022-11-28".to_string()));
        spec.headers.push(("Authorization", format!("Bearer {}", token)));
        let mut reconnect = || new_client().expect("client creation must succeed");
        let response = request_with_retry(&mut self.client, &spec, &mut reconnect)?;
        let status = response.status().as_u16();
        if status >= 400 {
            let text = response.text().unwrap_or_default();
            return Err(ProviderError::new(
                format!("GitHub API {}: {}", status, &text[..text.len().min(500)]),
                Some(status),
            ));
        }
        Ok(response)
    }

    fn repository_info(&mut self) -> Result<Value, ProviderError> {
        let path = format!("/repos/{}/{}", py_quote(&self.owner, false), py_quote(&self.repo, false));
        self.request(RequestSpec::new(Method::GET, format!("{}{}", api_base(), path)))?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 GitHub 响应失败：{}", e), None))
    }

    fn branch_diagnostic(&mut self, default_branch: Option<&str>) -> String {
        let path = format!(
            "/repos/{}/{}/branches",
            py_quote(&self.owner, false),
            py_quote(&self.repo, false)
        );
        let mut spec = RequestSpec::new(Method::GET, format!("{}{}", api_base(), path));
        spec.query.push(("per_page", "100".to_string()));
        let names: Vec<String> = self
            .request(spec)
            .ok()
            .and_then(|r| r.json::<Value>().ok())
            .map(|data| {
                data.as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.get("name").and_then(Value::as_str))
                            .filter(|name| !name.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let mut details = Vec::new();
        if let Some(branch) = default_branch {
            details.push(format!("仓库默认分支：{}", branch));
        }
        if !names.is_empty() {
            let shown: Vec<&str> = names.iter().take(20).map(String::as_str).collect();
            details.push(format!("可用分支：{}", shown.join("、")));
            if names.len() > 20 {
                details.push(format!("（仅显示前 20 个，共 {} 个）", names.len()));
            }
        }
        details.join("；")
    }
}

impl GitProvider for GitHubProvider {
    fn test_connection(&mut self) -> Result<(), ProviderError> {
        let info = self.repository_info()?;
        let default_branch = info
            .get("default_branch")
            .and_then(Value::as_str)
            .map(str::to_string);
        let configured = self.branch.trim().to_string();
        if configured.is_empty() {
            match default_branch {
                Some(branch) => {
                    self.branch = branch;
                    Ok(())
                }
                None => Err(ProviderError::new(
                    "仓库接口未返回默认分支，请手动填写分支名称",
                    None,
                )),
            }
        } else {
            let path = format!(
                "/repos/{}/{}/branches/{}",
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(&configured, false)
            );
            match self.request(RequestSpec::new(Method::GET, format!("{}{}", api_base(), path))) {
                Ok(_) => Ok(()),
                Err(error) if error.status_code != Some(404) => Err(error),
                Err(_) => {
                    let diagnostic = self.branch_diagnostic(default_branch.as_deref());
                    let suffix = if diagnostic.is_empty() {
                        String::new()
                    } else {
                        format!("。{}", diagnostic)
                    };
                    Err(ProviderError::new(
                        format!(
                            "仓库可访问，但分支“{}”不存在。请填写实际分支名称（分支栏留空可自动使用默认分支）{}",
                            configured, suffix
                        ),
                        Some(404),
                    ))
                }
            }
        }
    }

    fn list_path(&mut self, path: &str) -> Result<Vec<RemoteFile>, ProviderError> {
        let suffix = if path.is_empty() {
            String::new()
        } else {
            format!("/{}", py_quote(path, true))
        };
        let mut spec = RequestSpec::new(
            Method::GET,
            format!(
                "{}/repos/{}/{}/contents{}",
                api_base(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                suffix
            ),
        );
        if !self.branch.is_empty() {
            spec.query.push(("ref", self.branch.clone()));
        }
        let data = self.request(spec)?.json::<Value>().map_err(|e| {
            ProviderError::new(format!("解析 GitHub 目录响应失败：{}", e), None)
        })?;
        let items: Vec<Value> = match data {
            Value::Array(items) => items,
            other => vec![other],
        };
        Ok(items
            .iter()
            .map(|item| RemoteFile {
                path: item.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                name: item.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                size: item.get("size").and_then(Value::as_u64).unwrap_or(0),
                sha: item.get("sha").and_then(Value::as_str).map(str::to_string),
                download_url: item
                    .get("download_url")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                kind: if item.get("type").and_then(Value::as_str) == Some("dir") {
                    "dir".to_string()
                } else {
                    "file".to_string()
                },
            })
            .collect())
    }

    fn get_file_sha(&mut self, path: &str) -> Result<Option<String>, ProviderError> {
        let mut spec = RequestSpec::new(
            Method::GET,
            format!(
                "{}/repos/{}/{}/contents/{}",
                api_base(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(path, true)
            ),
        );
        if !self.branch.is_empty() {
            spec.query.push(("ref", self.branch.clone()));
        }
        let data = self.request(spec)?.json::<Value>().map_err(|e| {
            ProviderError::new(format!("解析 GitHub 文件响应失败：{}", e), None)
        })?;
        Ok(data.get("sha").and_then(Value::as_str).map(str::to_string))
    }

    fn get_branch_head(&mut self, branch: &str) -> Result<(String, String), ProviderError> {
        if branch.is_empty() {
            return Err(ProviderError::new("合并提交需要明确的分支名称", None));
        }
        let ref_sha = self
            .request(RequestSpec::new(
                Method::GET,
                format!(
                    "{}/repos/{}/{}/git/ref/heads/{}",
                    api_base(),
                    py_quote(&self.owner, false),
                    py_quote(&self.repo, false),
                    py_quote(branch, true)
                ),
            ))?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 GitHub 分支响应失败：{}", e), None))?;
        let commit_sha = ref_sha
            .pointer("/object/sha")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::new("GitHub 未返回分支头提交", None))?
            .to_string();
        let commit = self
            .request(RequestSpec::new(
                Method::GET,
                format!(
                    "{}/repos/{}/{}/git/commits/{}",
                    api_base(),
                    py_quote(&self.owner, false),
                    py_quote(&self.repo, false),
                    py_quote(&commit_sha, false)
                ),
            ))?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 GitHub 提交响应失败：{}", e), None))?;
        let tree_sha = commit
            .pointer("/tree/sha")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::new("GitHub 未返回分支头树对象", None))?
            .to_string();
        Ok((commit_sha, tree_sha))
    }

    fn create_blob(&mut self, content: &[u8]) -> Result<String, ProviderError> {
        let body = serde_json::json!({
            "content": BASE64.encode(content),
            "encoding": "base64",
        });
        let data = self
            .request({
                let mut spec = RequestSpec::new(
                    Method::POST,
                    format!(
                        "{}/repos/{}/{}/git/blobs",
                        api_base(),
                        py_quote(&self.owner, false),
                        py_quote(&self.repo, false)
                    ),
                );
                spec.json = Some(body);
                spec
            })?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 GitHub Blob 响应失败：{}", e), None))?;
        data.get("sha")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ProviderError::new("GitHub 未返回 Blob sha", None))
    }

    fn create_tree(
        &mut self,
        base_tree: &str,
        entries: &[(String, String)],
    ) -> Result<String, ProviderError> {
        let tree: Vec<Value> = entries
            .iter()
            .map(|(path, sha)| {
                serde_json::json!({
                    "path": path,
                    "mode": "100644",
                    "type": "blob",
                    "sha": sha,
                })
            })
            .collect();
        let body = serde_json::json!({
            "base_tree": base_tree,
            "tree": tree,
        });
        let data = self
            .request({
                let mut spec = RequestSpec::new(
                    Method::POST,
                    format!(
                        "{}/repos/{}/{}/git/trees",
                        api_base(),
                        py_quote(&self.owner, false),
                        py_quote(&self.repo, false)
                    ),
                );
                spec.json = Some(body);
                spec
            })?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 GitHub 树响应失败：{}", e), None))?;
        data.get("sha")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ProviderError::new("GitHub 未返回树 sha", None))
    }

    fn create_commit(
        &mut self,
        tree: &str,
        parent: &str,
        message: &str,
    ) -> Result<String, ProviderError> {
        let body = serde_json::json!({
            "message": message,
            "tree": tree,
            "parents": [parent],
        });
        let data = self
            .request({
                let mut spec = RequestSpec::new(
                    Method::POST,
                    format!(
                        "{}/repos/{}/{}/git/commits",
                        api_base(),
                        py_quote(&self.owner, false),
                        py_quote(&self.repo, false)
                    ),
                );
                spec.json = Some(body);
                spec
            })?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 GitHub 提交响应失败：{}", e), None))?;
        data.get("sha")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ProviderError::new("GitHub 未返回提交 sha", None))
    }

    fn update_ref(&mut self, branch: &str, commit: &str) -> Result<(), ProviderError> {
        let body = serde_json::json!({
            "sha": commit,
            "force": false,
        });
        let mut spec = RequestSpec::new(
            Method::PATCH,
            format!(
                "{}/repos/{}/{}/git/refs/heads/{}",
                api_base(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(branch, true)
            ),
        );
        spec.json = Some(body);
        self.request(spec)?;
        Ok(())
    }

    fn get_file(&mut self, path: &str) -> Result<(Vec<u8>, Option<String>), ProviderError> {
        let mut spec = RequestSpec::new(
            Method::GET,
            format!(
                "{}/repos/{}/{}/contents/{}",
                api_base(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(path, true)
            ),
        );
        if !self.branch.is_empty() {
            spec.query.push(("ref", self.branch.clone()));
        }
        let data = self.request(spec)?.json::<Value>().map_err(|e| {
            ProviderError::new(format!("解析 GitHub 文件响应失败：{}", e), None)
        })?;
        let sha = data.get("sha").and_then(Value::as_str).map(str::to_string);
        if data.get("encoding").and_then(Value::as_str) == Some("base64") {
            if let Some(content) = data.get("content").and_then(Value::as_str) {
                let clean: String = content.chars().filter(|c| !c.is_whitespace()).collect();
                if let Ok(bytes) = BASE64.decode(clean) {
                    return Ok((bytes, sha));
                }
            }
        }
        let url = data
            .get("download_url")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::new("GitHub 未返回文件内容或下载地址", None))?
            .to_string();
        // Large files (>1 MB) come back via the raw download URL; a 29 MP
        // photo is ~40 MB here, so retry the body download when a proxy cuts
        // the stream mid-transfer (reqwest surfaces that as a decode error).
        let mut reconnect = || new_client().expect("client creation must succeed");
        let mut last_error: Option<ProviderError> = None;
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(500 * attempt));
                self.client = reconnect();
            }
            let response = match request_with_retry(
                &mut self.client,
                &RequestSpec::new(Method::GET, url.clone()),
                &mut reconnect,
            ) {
                Ok(response) => response,
                Err(error) => {
                    last_error = Some(ProviderError::new(
                        format!("下载原始文件失败：{}", error.message),
                        error.status_code,
                    ));
                    continue;
                }
            };
            if response.status().as_u16() >= 400 {
                let status = response.status().as_u16();
                last_error = Some(ProviderError::new(
                    format!("下载原始文件失败：HTTP {}", status),
                    Some(status),
                ));
                continue;
            }
            match response.bytes() {
                Ok(bytes) => return Ok((bytes.to_vec(), sha)),
                Err(error) => {
                    last_error = Some(ProviderError::new(
                        format!("下载原始文件中断（可能是网络/代理问题）：{}", error),
                        None,
                    ));
                }
            }
        }
        Err(last_error.unwrap_or_else(|| ProviderError::new("下载原始文件失败".to_string(), None)))
    }

    fn put_file(
        &mut self,
        path: &str,
        content: &[u8],
        message: &str,
        sha: Option<&str>,
    ) -> Result<Value, ProviderError> {
        let mut fields: Vec<(&str, String)> = vec![
            ("message", serde_json::to_string(message).unwrap()),
            ("__BASE64__", String::new()),
        ];
        if !self.branch.is_empty() {
            fields.push(("branch", serde_json::to_string(&self.branch).unwrap()));
        }
        if let Some(sha) = sha {
            fields.push(("sha", serde_json::to_string(sha).unwrap()));
        }
        let refs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let body = super::base::json_with_base64(&refs, "content", content);
        let mut spec = RequestSpec::new(
            Method::PUT,
            format!(
                "{}/repos/{}/{}/contents/{}",
                api_base(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(path, true)
            ),
        );
        spec.raw_body = Some(std::sync::Arc::new(body));
        // A 25 MB base64 body over a slow proxy link needs far more than the
        // default 60s; 15 minutes matches Python-style large uploads.
        spec.timeout = Some(std::time::Duration::from_secs(900));
        self.request(spec)?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 GitHub 提交响应失败：{}", e), None))
    }

    fn reset_connection(&mut self) -> Client {
        let fresh = new_client().expect("client creation must succeed");
        self.client = fresh.clone();
        fresh
    }
}
