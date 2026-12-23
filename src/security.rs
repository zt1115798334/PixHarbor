//! Access tokens live in the operating system credential store, never in the
//! database, configuration files or logs. Mirrors `gitnest/security.py`.

use keyring::{Entry, Error};

use crate::config::KEYRING_SERVICE;
use crate::database::RepositoryInput;

pub fn save_token(repository: &RepositoryInput, token: &str) -> Result<(), String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Token 不能为空".to_string());
    }
    let entry = Entry::new(KEYRING_SERVICE, &repository.credential_key())
        .map_err(|e| format!("凭据库不可用：{}", e))?;
    entry
        .set_password(token)
        .map_err(|e| format!("保存凭据失败：{}", e))?;
    // A build without an enabled OS credential-store backend reports success
    // here but persists nothing. Read the value back so the user gets a clear
    // error instead of silently losing the token.
    match entry.get_password() {
        Ok(stored) if stored == token => Ok(()),
        Ok(_) => Err("凭据库写入后校验不一致，令牌未真正保存".to_string()),
        Err(error) => Err(format!(
            "凭据库写入后无法读回，令牌未真正保存（{}）",
            error
        )),
    }
}

pub fn get_token(repository: &RepositoryInput) -> Option<String> {
    let entry = Entry::new(KEYRING_SERVICE, &repository.credential_key()).ok()?;
    match entry.get_password() {
        Ok(token) => Some(token),
        Err(Error::NoEntry) => None,
        Err(_) => None,
    }
}

pub fn delete_token(repository: &RepositoryInput) {
    if let Ok(entry) = Entry::new(KEYRING_SERVICE, &repository.credential_key()) {
        match entry.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(_) => {}
        }
    }
}

// ---------- account tokens (账号登录) ----------

fn account_key(platform: &str, login: &str) -> String {
    format!("account:{}:{}", platform, login)
}

/// Persist a logged-in account's token, with write-then-read-back verification
/// (same silent-loss guard as `save_token`).
pub fn save_account_token(platform: &str, login: &str, token: &str) -> Result<(), String> {
    let entry = Entry::new(KEYRING_SERVICE, &account_key(platform, login))
        .map_err(|e| format!("凭据库不可用：{}", e))?;
    entry
        .set_password(token)
        .map_err(|e| format!("保存凭据失败：{}", e))?;
    match entry.get_password() {
        Ok(stored) if stored == token => Ok(()),
        Ok(_) => Err("凭据库写入后校验不一致，令牌未真正保存".to_string()),
        Err(error) => Err(format!("凭据库写入后无法读回，令牌未真正保存（{}）", error)),
    }
}

pub fn get_account_token(platform: &str, login: &str) -> Option<String> {
    let entry = Entry::new(KEYRING_SERVICE, &account_key(platform, login)).ok()?;
    entry.get_password().ok()
}

pub fn delete_account_token(platform: &str, login: &str) {
    if let Ok(entry) = Entry::new(KEYRING_SERVICE, &account_key(platform, login)) {
        match entry.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(_) => {}
        }
    }
}

/// The account currently selected for a platform (login name + token), based
/// on the `account_login:<platform>` setting in SQLite.
pub fn current_account(platform: &str) -> Option<(String, String)> {
    let settings = crate::database::get_settings().ok()?;
    let key = format!("account_login:{}", platform);
    let login = settings.get(&key)?.clone();
    let token = get_account_token(platform, &login)?;
    Some((login, token))
}

pub fn set_current_account(platform: &str, login: &str) {
    let _ = crate::database::set_setting(&format!("account_login:{}", platform), login);
}

pub fn clear_current_account(platform: &str) {
    let _ = crate::database::set_setting(&format!("account_login:{}", platform), "");
}

/// All currently logged-in accounts: (platform, login) pairs.
pub fn logged_in_accounts() -> Vec<(String, String)> {
    let mut result = Vec::new();
    if let Ok(settings) = crate::database::get_settings() {
        for platform in ["github", "gitee"] {
            if let Some(login) = settings
                .get(&format!("account_login:{}", platform))
                .filter(|l| !l.is_empty())
            {
                result.push((platform.to_string(), login.clone()));
            }
        }
    }
    result
}
