//! Account login flows.
//!
//! GitHub removed password authentication for its REST API in November 2020,
//! so "account login" there means the official OAuth **device flow**: the app
//! shows a one-time code, the user signs in with username/password (+2FA) at
//! github.com/login/device, and the app polls for the resulting token.
//!
//! Gitee supports OAuth2 **password grant**, which exchanges a username and
//! password directly for a token.
//!
//! Both flows need a one-time OAuth app registration by the user:
//! - GitHub: Settings → Developer settings → OAuth Apps (only a Client ID is
//!   needed; the device flow does not use a client secret).
//! - Gitee: 设置 → 安全设置 → 个人授权应用 (Client ID + Client Secret).

use serde_json::Value;

use crate::providers::gitee;
use crate::providers::github;

/// Base URL of github.com (login endpoints). Overridable for tests.
pub fn github_web_base() -> String {
    std::env::var("PIXHARBOR_GITHUB_WEB").unwrap_or_else(|_| "https://github.com".to_string())
}

/// Base URL of gitee.com (OAuth endpoints). Overridable for tests.
pub fn gitee_web_base() -> String {
    std::env::var("PIXHARBOR_GITEE_WEB").unwrap_or_else(|_| "https://gitee.com".to_string())
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("pixharbor/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("无法创建 HTTP 客户端：{}", e))
}

/// The first step of the GitHub device flow.
#[derive(Debug, Clone)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
    pub expires_in: u64,
}

impl DeviceCode {
    /// GitHub's device page accepts `?user_code=` and pre-fills the form,
    /// so the browser lands straight on the confirm step (one-click login).
    pub fn verification_uri_complete(&self) -> String {
        let separator = if self.verification_uri.contains('?') {
            '&'
        } else {
            '?'
        };
        format!(
            "{}{}user_code={}",
            self.verification_uri, separator, self.user_code
        )
    }
}

/// Open a URL in the system default browser.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // `start` is a cmd builtin; the empty "" quotes the window title so
        // URLs containing spaces or `&` survive.
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Start the GitHub device flow: ask for a device + user code pair.
pub fn github_device_start(client_id: &str) -> Result<DeviceCode, String> {
    let form = [
        ("client_id".to_string(), client_id.to_string()),
        ("scope".to_string(), "repo".to_string()),
    ];
    let response = client()?
        .post(format!("{}/login/device/code", github_web_base()))
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(encode_form(&form))
        .send()
        .map_err(|e| format!("请求设备码失败：{}", e))?;
    let status = response.status().as_u16();
    let data: Value = response.json().map_err(|e| format!("解析设备码响应失败：{}", e))?;
    if status >= 400 {
        return Err(format!(
            "GitHub 返回 {}：{}",
            status,
            data.get("error_description")
                .and_then(Value::as_str)
                .unwrap_or("请检查 Client ID 是否正确")
        ));
    }
    Ok(DeviceCode {
        device_code: data
            .get("device_code")
            .and_then(Value::as_str)
            .ok_or_else(|| "GitHub 未返回 device_code".to_string())?
            .to_string(),
        user_code: data
            .get("user_code")
            .and_then(Value::as_str)
            .ok_or_else(|| "GitHub 未返回 user_code".to_string())?
            .to_string(),
        verification_uri: data
            .get("verification_uri")
            .and_then(Value::as_str)
            .unwrap_or("https://github.com/login/device")
            .to_string(),
        interval: data.get("interval").and_then(Value::as_u64).unwrap_or(5),
        expires_in: data.get("expires_in").and_then(Value::as_u64).unwrap_or(900),
    })
}

/// Result of one device-flow poll.
#[derive(Debug, Clone, PartialEq)]
pub enum DevicePoll {
    /// The user has not finished authorizing yet; keep polling.
    Pending,
    /// The user denied the request.
    Denied,
    /// The device code expired.
    Expired,
    /// Authorization complete, this is the access token.
    Success(String),
}

/// Poll the GitHub token endpoint once during a device flow.
pub fn github_device_poll(client_id: &str, device_code: &str) -> Result<DevicePoll, String> {
    let form = [
        ("client_id".to_string(), client_id.to_string()),
        ("device_code".to_string(), device_code.to_string()),
        (
            "grant_type".to_string(),
            "urn:ietf:params:oauth:grant-type:device_code".to_string(),
        ),
    ];
    let response = client()?
        .post(format!("{}/login/oauth/access_token", github_web_base()))
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(encode_form(&form))
        .send()
        .map_err(|e| format!("轮询授权状态失败：{}", e))?;
    let data: Value = response
        .json()
        .map_err(|e| format!("解析授权响应失败：{}", e))?;
    if let Some(token) = data.get("access_token").and_then(Value::as_str) {
        return Ok(DevicePoll::Success(token.to_string()));
    }
    match data.get("error").and_then(Value::as_str) {
        Some("authorization_pending") => Ok(DevicePoll::Pending),
        Some("slow_down") => Ok(DevicePoll::Pending),
        Some("access_denied") => Ok(DevicePoll::Denied),
        Some("expired_token") => Ok(DevicePoll::Expired),
        other => Err(format!(
            "授权失败：{}",
            other
                .map(|e| e.to_string())
                .or_else(|| data
                    .get("error_description")
                    .and_then(Value::as_str)
                    .map(str::to_string))
                .unwrap_or_else(|| "未知错误".to_string())
        )),
    }
}

/// Fetch the GitHub account login name for a token.
pub fn github_user_login(token: &str) -> Result<String, String> {
    let data: Value = client()?
        .get(format!("{}/user", github::api_base()))
        .header("Accept", "application/vnd.github+json")
        .header("Authorization", format!("Bearer {}", token))
        .send()
        .map_err(|e| format!("请求账号信息失败：{}", e))?
        .json()
        .map_err(|e| format!("解析账号信息失败：{}", e))?;
    data.get("login")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "GitHub 未返回账号名，令牌可能无效".to_string())
}

/// Gitee OAuth2 password grant: exchange username/password for a token.
pub fn gitee_password_login(
    username: &str,
    password: &str,
    client_id: &str,
    client_secret: &str,
) -> Result<String, String> {
    let form = [
        ("grant_type".to_string(), "password".to_string()),
        ("client_id".to_string(), client_id.to_string()),
        ("client_secret".to_string(), client_secret.to_string()),
        ("username".to_string(), username.to_string()),
        ("password".to_string(), password.to_string()),
    ];
    let response = client()?
        .post(format!("{}/oauth/token", gitee_web_base()))
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(encode_form(&form))
        .send()
        .map_err(|e| format!("登录请求失败：{}", e))?;
    let status = response.status().as_u16();
    let data: Value = response.json().map_err(|e| format!("解析登录响应失败：{}", e))?;
    if let Some(token) = data.get("access_token").and_then(Value::as_str) {
        return Ok(token.to_string());
    }
    Err(format!(
        "Gitee 返回 {}：{}",
        status,
        data.get("error_description")
            .or_else(|| data.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("用户名、密码或应用凭证不正确")
    ))
}

/// Fetch the Gitee account login name for a token.
pub fn gitee_user_login(token: &str) -> Result<String, String> {
    let data: Value = client()?
        .get(format!("{}/user", gitee::api_base()))
        .query(&[("access_token", token)])
        .send()
        .map_err(|e| format!("请求账号信息失败：{}", e))?
        .json()
        .map_err(|e| format!("解析账号信息失败：{}", e))?;
    data.get("login")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Gitee 未返回账号名，令牌可能无效".to_string())
}

/// `application/x-www-form-urlencoded` encoding matching Python's urlencode.
fn encode_form(form: &[(String, String)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .finish()
}
