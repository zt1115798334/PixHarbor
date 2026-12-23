//! Credential-store round-trip test.
//!
//! Regression guard for the bug where keyring 3.x reported a successful
//! `set_password` while persisting nothing, so every saved token vanished and
//! uploads failed with "系统凭据库中没有该仓库的 Token".

use pixharbor::database::RepositoryInput;
use pixharbor::security;

fn temp_repo(suffix: &str) -> RepositoryInput {
    RepositoryInput {
        name: "test".to_string(),
        platform: "github".to_string(),
        owner: format!("pixharbor-selftest-{}", std::process::id()),
        repo: suffix.to_string(),
        branch: "main".to_string(),
        base_path: "images".to_string(),
    }
}

#[test]
fn token_round_trips_through_the_os_credential_store() {
    let repo = temp_repo("roundtrip");
    security::delete_token(&repo);
    assert_eq!(security::get_token(&repo), None, "store should start empty");

    match security::save_token(&repo, "ghp_selftest_token") {
        Ok(()) => {}
        Err(error) if error.starts_with("凭据库不可用") || error.starts_with("保存凭据失败") => {
            // Headless CI without a desktop session has no credential store at
            // all. Skip there, but never hide a "wrote but cannot read back"
            // mismatch: that is exactly the silent-data-loss bug.
            eprintln!("skipping: no credential store available ({})", error);
            return;
        }
        Err(error) => panic!("save_token failed unexpectedly: {}", error),
    }

    assert_eq!(
        security::get_token(&repo).as_deref(),
        Some("ghp_selftest_token"),
        "token must be readable right after saving"
    );

    security::delete_token(&repo);
    assert_eq!(security::get_token(&repo), None, "delete must remove it");
}

#[test]
fn saving_an_empty_token_is_rejected() {
    let repo = temp_repo("empty");
    assert!(security::save_token(&repo, "   ").is_err());
}
