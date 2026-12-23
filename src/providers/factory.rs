//! Provider factory. Mirrors `gitnest/providers/factory.py`.

use super::base::{GitProvider, ProviderError};
use super::gitee::GiteeProvider;
use super::github::GitHubProvider;
use crate::database::RepositoryInput;

pub fn create_provider(
    repository: &RepositoryInput,
    token: &str,
) -> Result<Box<dyn GitProvider>, ProviderError> {
    match repository.platform.to_ascii_lowercase().as_str() {
        "github" => Ok(Box::new(GitHubProvider::new(
            &repository.owner,
            &repository.repo,
            &repository.branch,
            token,
        )?)),
        "gitee" => Ok(Box::new(GiteeProvider::new(
            &repository.owner,
            &repository.repo,
            &repository.branch,
            token,
        )?)),
        other => Err(ProviderError::new(format!("不支持的平台：{}", other), None)),
    }
}
