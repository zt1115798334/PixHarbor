//! Gitee v5 Contents API adapter. Mirrors `gitnest/providers/gitee.py`.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use reqwest::blocking::{Client, Response};
use reqwest::Method;
use serde_json::Value;

use super::base::{
    new_client, py_quote, request_with_retry, GitProvider, ProviderError, RemoteFile, RequestSpec,
};

/// Base URL of the Gitee v5 API. Overridable for self-hosted instances and
/// integration tests.
pub fn api_base() -> String {
    std::env::var("PIXHARBOR_GITEE_API").unwrap_or_else(|_| "https://gitee.com/api/v5".to_string())
}

fn api() -> String {
    api_base()
}

pub struct GiteeProvider {
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub token: String,
    pub client: Client,
}

impl GiteeProvider {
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
        spec.query.push(("access_token", token));
        let mut reconnect = || new_client().expect("client creation must succeed");
        let response = request_with_retry(&mut self.client, &spec, &mut reconnect)?;
        let status = response.status().as_u16();
        if status >= 400 {
            let text = response.text().unwrap_or_default();
            return Err(ProviderError::new(
                format!("Gitee API {}: {}", status, &text[..text.len().min(500)]),
                Some(status),
            ));
        }
        Ok(response)
    }

    fn ensure_branch(&mut self) -> Result<(), ProviderError> {
        if !self.branch.is_empty() {
            return Ok(());
        }
        let path = format!(
            "{}/repos/{}/{}",
            &api(),
            py_quote(&self.owner, false),
            py_quote(&self.repo, false)
        );
        let info = self
            .request(RequestSpec::new(Method::GET, path))?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 Gitee 响应失败：{}", e), None))?;
        let info = info.as_object().ok_or_else(|| {
            ProviderError::new("Gitee 仓库信息返回格式异常，请检查仓库地址与令牌", None)
        })?;
        self.branch = info
            .get("default_branch")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if self.branch.is_empty() {
            return Err(ProviderError::new(
                "Gitee 仓库未返回默认分支，请在仓库配置中手动填写分支",
                None,
            ));
        }
        Ok(())
    }
}

impl GitProvider for GiteeProvider {
    fn test_connection(&mut self) -> Result<(), ProviderError> {
        self.ensure_branch()?;
        let path = format!(
            "{}/repos/{}/{}/branches/{}",
            &api(),
            py_quote(&self.owner, false),
            py_quote(&self.repo, false),
            py_quote(&self.branch, false)
        );
        self.request(RequestSpec::new(Method::GET, path))?;
        Ok(())
    }

    fn list_path(&mut self, path: &str) -> Result<Vec<RemoteFile>, ProviderError> {
        self.ensure_branch()?;
        let suffix = if path.is_empty() {
            String::new()
        } else {
            format!("/{}", py_quote(path, true))
        };
        let mut spec = RequestSpec::new(
            Method::GET,
            format!(
                "{}/repos/{}/{}/contents{}",
                &api(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                suffix
            ),
        );
        spec.query.push(("ref", self.branch.clone()));
        let data = self.request(spec)?.json::<Value>().map_err(|e| {
            ProviderError::new(format!("解析 Gitee 目录响应失败：{}", e), None)
        })?;
        let items: Vec<Value> = match data {
            Value::Array(items) => items,
            other => vec![other],
        };
        Ok(items
            .iter()
            .map(|item| {
                let kind = item.get("type").and_then(Value::as_str).unwrap_or("file");
                RemoteFile {
                    path: item.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                    name: item.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    size: item.get("size").and_then(Value::as_u64).unwrap_or(0),
                    sha: item.get("sha").and_then(Value::as_str).map(str::to_string),
                    download_url: item
                        .get("download_url")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    kind: if kind == "dir" || kind == "tree" {
                        "dir".to_string()
                    } else {
                        "file".to_string()
                    },
                }
            })
            .collect())
    }

    fn get_file_sha(&mut self, path: &str) -> Result<Option<String>, ProviderError> {
        self.ensure_branch()?;
        let mut spec = RequestSpec::new(
            Method::GET,
            format!(
                "{}/repos/{}/{}/contents/{}",
                &api(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(path, true)
            ),
        );
        spec.query.push(("ref", self.branch.clone()));
        let data = self.request(spec)?.json::<Value>().map_err(|e| {
            ProviderError::new(format!("解析 Gitee 文件响应失败：{}", e), None)
        })?;
        match data.as_object() {
            Some(data) => Ok(data.get("sha").and_then(Value::as_str).map(str::to_string)),
            None => Err(ProviderError::new("远程路径不是文件", Some(404))),
        }
    }

    fn get_branch_head(&mut self, branch: &str) -> Result<(String, String), ProviderError> {
        self.ensure_branch()?;
        // Gitee has no /git/ref endpoint; /branches/{ref} returns the head
        // commit with its tree nested under commit.commit.tree.
        let data = self
            .request({
                let mut spec = RequestSpec::new(
                    Method::GET,
                    format!(
                        "{}/repos/{}/{}/branches/{}",
                        &api(),
                        py_quote(&self.owner, false),
                        py_quote(&self.repo, false),
                        py_quote(branch, true)
                    ),
                );
                spec.query.push(("ref", branch.to_string()));
                spec
            })?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 Gitee 分支响应失败：{}", e), None))?;
        let commit_sha = data
            .pointer("/commit/sha")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::new("Gitee 未返回分支头提交", None))?
            .to_string();
        let tree_sha = data
            .pointer("/commit/commit/tree/sha")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::new("Gitee 未返回分支头树对象", None))?
            .to_string();
        Ok((commit_sha, tree_sha))
    }

    fn create_blob(&mut self, content: &[u8]) -> Result<String, ProviderError> {
        self.ensure_branch()?;
        let body = super::base::json_with_base64(
            &[("__BASE64__", ""), ("encoding", "\"base64\"")],
            "content",
            content,
        );
        let data = self
            .request({
                let mut spec = RequestSpec::new(
                    Method::POST,
                    format!(
                        "{}/repos/{}/{}/git/blobs",
                        &api(),
                        py_quote(&self.owner, false),
                        py_quote(&self.repo, false)
                    ),
                );
                spec.raw_body = Some(std::sync::Arc::new(body));
                spec
            })?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 Gitee Blob 响应失败：{}", e), None))?;
        data.get("sha")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ProviderError::new("Gitee 未返回 Blob sha", None))
    }

    fn create_tree(
        &mut self,
        base_tree: &str,
        entries: &[(String, String)],
    ) -> Result<String, ProviderError> {
        self.ensure_branch()?;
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
                        &api(),
                        py_quote(&self.owner, false),
                        py_quote(&self.repo, false)
                    ),
                );
                spec.json = Some(body);
                spec
            })?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 Gitee 树响应失败：{}", e), None))?;
        data.get("sha")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ProviderError::new("Gitee 未返回树 sha", None))
    }

    fn create_commit(
        &mut self,
        tree: &str,
        parent: &str,
        message: &str,
    ) -> Result<String, ProviderError> {
        self.ensure_branch()?;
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
                        &api(),
                        py_quote(&self.owner, false),
                        py_quote(&self.repo, false)
                    ),
                );
                spec.json = Some(body);
                spec
            })?
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 Gitee 提交响应失败：{}", e), None))?;
        data.get("sha")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ProviderError::new("Gitee 未返回提交 sha", None))
    }

    fn update_ref(&mut self, branch: &str, commit: &str) -> Result<(), ProviderError> {
        self.ensure_branch()?;
        let body = serde_json::json!({
            "sha": commit,
            "force": false,
        });
        let mut spec = RequestSpec::new(
            Method::PATCH,
            format!(
                "{}/repos/{}/{}/git/refs/heads/{}",
                &api(),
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
        self.ensure_branch()?;
        let mut spec = RequestSpec::new(
            Method::GET,
            format!(
                "{}/repos/{}/{}/contents/{}",
                &api(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(path, true)
            ),
        );
        spec.query.push(("ref", self.branch.clone()));
        let data = self.request(spec)?.json::<Value>().map_err(|e| {
            ProviderError::new(format!("解析 Gitee 文件响应失败：{}", e), None)
        })?;
        let data = match data.as_object() {
            Some(data) => data,
            None => return Err(ProviderError::new("远程路径不是文件", Some(404))),
        };
        let sha = data.get("sha").and_then(Value::as_str).map(str::to_string);
        if let Some(encoded) = data.get("content").and_then(Value::as_str) {
            if let Ok(bytes) = BASE64.decode(encoded) {
                return Ok((bytes, sha));
            }
        }
        let url = match data.get("download_url").and_then(Value::as_str) {
            Some(url) => url.to_string(),
            None => {
                let message = data
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(200)
                    .collect::<String>();
                let suffix = if message.is_empty() {
                    String::new()
                } else {
                    format!("：{}", message)
                };
                return Err(ProviderError::new(
                    format!("Gitee 未返回文件内容或下载地址{}", suffix),
                    Some(404),
                ));
            }
        };
        let mut reconnect = || new_client().expect("client creation must succeed");
        let response = request_with_retry(
            &mut self.client,
            &RequestSpec::new(Method::GET, url),
            &mut reconnect,
        )
        .map_err(|e| ProviderError::new(format!("下载失败：{}", e.message), e.status_code))?;
        if response.status().as_u16() >= 400 {
            let status = response.status().as_u16();
            return Err(ProviderError::new(format!("下载失败：HTTP {}", status), Some(status)));
        }
        Ok((
            response
                .bytes()
                .map_err(|e| {
                    ProviderError::new(
                        format!("下载原始文件中断（可能是网络/代理问题）：{}", e),
                        None,
                    )
                })?
                .to_vec(),
            sha,
        ))
    }

    fn put_file(
        &mut self,
        path: &str,
        content: &[u8],
        message: &str,
        sha: Option<&str>,
    ) -> Result<Value, ProviderError> {
        self.ensure_branch()?;
        let mut form = vec![
            ("access_token".to_string(), self.token.clone()),
            ("content".to_string(), BASE64.encode(content)),
            ("message".to_string(), message.to_string()),
            ("branch".to_string(), self.branch.clone()),
        ];
        // Gitee v5 uses POST for a new file and PUT for an update.
        let method = if sha.is_some() { Method::PUT } else { Method::POST };
        if let Some(sha) = sha {
            form.push(("sha".to_string(), sha.to_string()));
        }
        let mut spec = RequestSpec::new(
            method,
            format!(
                "{}/repos/{}/{}/contents/{}",
                &api(),
                py_quote(&self.owner, false),
                py_quote(&self.repo, false),
                py_quote(path, true)
            ),
        );
        spec.form = Some(form);
        // Large base64 uploads over slow links need far more than 60s.
        spec.timeout = Some(std::time::Duration::from_secs(900));
        let mut reconnect = || new_client().expect("client creation must succeed");
        let response = request_with_retry(&mut self.client, &spec, &mut reconnect)?;
        let status = response.status().as_u16();
        if status >= 400 {
            let text = response.text().unwrap_or_default();
            return Err(ProviderError::new(
                format!("Gitee API {}: {}", status, &text[..text.len().min(500)]),
                Some(status),
            ));
        }
        response
            .json::<Value>()
            .map_err(|e| ProviderError::new(format!("解析 Gitee 提交响应失败：{}", e), None))
    }

    fn reset_connection(&mut self) -> Client {
        let fresh = new_client().expect("client creation must succeed");
        self.client = fresh.clone();
        fresh
    }
}
