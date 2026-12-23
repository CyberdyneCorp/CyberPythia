//! Updates of a single issue, pull request or repository, driven by webhooks.
//!
//! Each returns whether there was anything to do.

use super::App;
use super::metrics::RemoteFacts;
use crate::domain::entities::Repository;
use crate::error::AppResult;
use crate::ports::{GitHubError, GitHubResult, IssueOrPullRequest, RepositoryAccess};

impl App {
    pub(super) async fn sync_issue(&self, full_name: &str, number: i64) -> AppResult<bool> {
        let Some((repository, token)) = self.repository_with_token(full_name).await? else {
            return Ok(false);
        };
        let access = access(&repository, &token);
        match found(self.ports.github.issue(access, number).await)? {
            None => Ok(false),
            Some(IssueOrPullRequest::PullRequest) => {
                self.sync_pull_request(full_name, number).await
            }
            Some(IssueOrPullRequest::Issue(issue)) => {
                self.ports.issues.save_many(&[*issue]).await?;
                self.recompute_metrics(&repository, RemoteFacts::default()).await?;
                Ok(true)
            }
        }
    }

    pub(super) async fn sync_pull_request(&self, full_name: &str, number: i64) -> AppResult<bool> {
        let Some((repository, token)) = self.repository_with_token(full_name).await? else {
            return Ok(false);
        };
        let access = access(&repository, &token);
        let Some(pr) = found(self.ports.github.pull_request(access, number).await)? else {
            return Ok(false);
        };
        self.ports.pull_requests.save_many(&[pr]).await?;
        self.recompute_metrics(&repository, RemoteFacts::default()).await?;
        Ok(true)
    }

    pub(super) async fn update_repository(&self, full_name: &str) -> AppResult<bool> {
        let Some((mut repository, token)) = self.repository_with_token(full_name).await? else {
            return Ok(false);
        };
        let data = found(self.ports.github.repository(access(&repository, &token)).await)?;
        let Some(data) = data else { return Ok(false) };
        super::sync::apply_metadata(&mut repository, data);
        self.ports.repositories.save(&repository).await?;
        Ok(true)
    }

    /// Stop indexing a repository that was deleted on GitHub.
    pub(super) async fn remove_repository(&self, full_name: &str) -> AppResult<bool> {
        let repository = self.ports.repositories.get_by_full_name(full_name).await?;
        let Some(mut repository) = repository else { return Ok(false) };
        repository.enabled = false;
        self.ports.repositories.save(&repository).await?;
        Ok(true)
    }

    async fn repository_with_token(
        &self,
        full_name: &str,
    ) -> AppResult<Option<(Repository, String)>> {
        let repository = self.ports.repositories.get_by_full_name(full_name).await?;
        let Some(repository) = repository.filter(|r| r.enabled) else { return Ok(None) };
        let token = self.credential_for(repository.connection_id).await?;
        Ok(Some((repository, token)))
    }
}

fn access<'a>(repository: &'a Repository, token: &'a str) -> RepositoryAccess<'a> {
    RepositoryAccess {
        token,
        full_name: repository.full_name.as_str(),
        repository_id: repository.id,
    }
}

/// Turn "not found" into `None`.
pub(super) fn found<T>(result: GitHubResult<T>) -> GitHubResult<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(GitHubError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}
