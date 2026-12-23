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
