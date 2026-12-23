//! The `GitHub` port. Payloads are stored raw before they are decoded.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use async_trait::async_trait;
use bytes::Bytes;
use mnemosyne_core::domain::entities::{Issue, Milestone, PullRequest, REQUIRED_PERMISSIONS};
use mnemosyne_core::ports::{
    CredentialInfo, GitHub, GitHubResult, IssueOrPullRequest, RepositoryAccess, RepositoryData,
    TreeEntry,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::encode_path;
use super::payloads::{
    Account, AlertPayload, FilePayload, InstallationPayload, IssuePayload, MilestonePayload,
    PullRequestPayload, RepositoryPayload, ReviewPayload, TreePayload,
};
use super::transport::{Transport, is_refused};
use crate::object_storage::ObjectStorage;

pub struct GitHubClient {
    transport: Transport,
    snapshots: Arc<ObjectStorage>,
}

impl GitHubClient {
    /// `max_wait` is the longest wait for a rate limit to reset.
    pub fn new(
        http: reqwest::Client,
        api_url: &str,
        max_wait: Duration,
        snapshots: Arc<ObjectStorage>,
    ) -> Self {
        Self { transport: Transport::new(http, api_url, max_wait), snapshots }
    }

    async fn get<T: DeserializeOwned>(&self, token: &str, path: &str) -> GitHubResult<T> {
        parse(&self.transport.get(token, path).await?)
    }

    async fn is_readable(&self, token: &str, path: &str) -> GitHubResult<bool> {
        match self.transport.get(token, path).await {
            Ok(_) => Ok(true),
            Err(error) if is_refused(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Every page of one of the repository's listings, after storing them as one JSON array.
    async fn stored_pages(
        &self,
        access: RepositoryAccess<'_>,
        listing: &str,
        snapshot: &str,
    ) -> GitHubResult<Vec<Bytes>> {
        let path = format!("{}/{listing}?state=all", repository_path(access));
        let pages = self.transport.get_pages(access.token, &path).await?;
        self.store(access, snapshot, joined_array(&pages)).await?;
        Ok(pages)
    }

    async fn store(
        &self,
        access: RepositoryAccess<'_>,
        name: &str,
        pieces: Vec<Bytes>,
    ) -> GitHubResult<()> {
        let key = format!("raw/github{}/{name}.json", repository_path(access));
        Ok(self.snapshots.put_json(&key, pieces).await?)
    }

    async fn reviews(
        &self,
        access: RepositoryAccess<'_>,
        number: i64,
    ) -> GitHubResult<Vec<ReviewPayload>> {
        let path = format!("{}/pulls/{number}/reviews?", repository_path(access));
        parse_pages(self.transport.get_pages(access.token, &path).await?)
    }
}

#[async_trait]
impl GitHub for GitHubClient {
    async fn validate_token(&self, token: &str) -> GitHubResult<CredentialInfo> {
        let user: Account = self.get(token, "/user").await?;
        // Fine-grained tokens do not list their permissions, so try them.
        let mut permissions = vec!["metadata"];
        if self.is_readable(token, "/user/repos?per_page=1").await? {
            permissions.extend(["contents", "pull_requests"]);
        }
        if self.is_readable(token, "/issues?per_page=1&filter=all").await? {
            permissions.push("issues");
        }
        permissions.sort_unstable();
        Ok(CredentialInfo {
            login: user.login,
            owner_type: user.kind.unwrap_or_else(|| "User".to_owned()),
            permissions: permissions.into_iter().map(str::to_owned).collect(),
        })
    }

    async fn validate_installation_token(
        &self,
        token: &str,
        owner: Option<&str>,
    ) -> GitHubResult<CredentialInfo> {
        // Installation tokens cannot read /user.
        let installed: InstallationPayload =
            self.get(token, "/installation/repositories?per_page=1").await?;
        let first_owner = || installed.repositories.into_iter().next()?.owner;
        let login = match owner {
            Some(owner) => owner.to_owned(),
            None => first_owner().map(|owner| owner.login).unwrap_or_default(),
        };
        Ok(CredentialInfo {
            login,
            owner_type: "Organization".to_owned(),
            permissions: REQUIRED_PERMISSIONS.map(str::to_owned).to_vec(),
        })
    }

    async fn list_repositories(&self, token: &str) -> GitHubResult<Vec<RepositoryData>> {
        let path = "/user/repos?sort=updated&affiliation=owner,organization_member";
        let repositories: Vec<RepositoryPayload> =
            parse_pages(self.transport.get_pages(token, path).await?)?;
        Ok(repositories.into_iter().map(RepositoryData::from).collect())
    }

    async fn list_installation_repositories(
        &self,
        token: &str,
    ) -> GitHubResult<Vec<RepositoryData>> {
        let pages = self.transport.get_pages(token, "/installation/repositories?").await?;
        let mut repositories = Vec::new();
        for page in pages {
            let page: InstallationPayload = parse(&page)?;
            repositories.extend(page.repositories.into_iter().map(RepositoryData::from));
        }
        Ok(repositories)
    }

    async fn rate_limit(&self, token: &str) -> GitHubResult<Value> {
        let limits: Value = self.get(token, "/rate_limit").await?;
        let core = &limits["resources"]["core"];
        let number = |name: &str| core[name].as_i64().unwrap_or(0);
        Ok(json!({"limit": number("limit"), "remaining": number("remaining")}))
    }

    async fn repository(&self, access: RepositoryAccess<'_>) -> GitHubResult<RepositoryData> {
        let payload = self.transport.get(access.token, &repository_path(access)).await?;
        self.store(access, "metadata", vec![payload.clone()]).await?;
        parse::<RepositoryPayload>(&payload).map(RepositoryData::from)
    }

    async fn file_content(&self, access: RepositoryAccess<'_>, path: &str) -> GitHubResult<String> {
        let path = format!("{}/contents/{}", repository_path(access), encode_path(path));
        let file: FilePayload = self.get(access.token, &path).await?;
        Ok(file.into_text().context("GitHub returned unreadable file content")?)
    }

    async fn tree(
        &self,
        access: RepositoryAccess<'_>,
        branch: &str,
    ) -> GitHubResult<Vec<TreeEntry>> {
        let branch = encode_path(branch);
        let path = format!("{}/git/trees/{branch}?recursive=1", repository_path(access));
        let payload = self.transport.get(access.token, &path).await?;
        self.store(access, "tree", vec![payload.clone()]).await?;
        parse::<TreePayload>(&payload).map(TreePayload::into_files)
    }

    async fn issues(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<Issue>> {
        let mut issues = Vec::new();
        for page in self.stored_pages(access, "issues", "issues").await? {
            for payload in parse::<Vec<IssuePayload>>(&page)? {
                if let IssueOrPullRequest::Issue(issue) = payload.into_entity(access.repository_id)
                {
                    issues.push(*issue);
                }
            }
        }
        Ok(issues)
    }

    async fn issue(
        &self,
        access: RepositoryAccess<'_>,
        number: i64,
    ) -> GitHubResult<IssueOrPullRequest> {
        let path = format!("{}/issues/{number}", repository_path(access));
        let payload: IssuePayload = self.get(access.token, &path).await?;
        Ok(payload.into_entity(access.repository_id))
    }

    async fn pull_requests(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<PullRequest>> {
        let mut pull_requests = Vec::new();
        for page in self.stored_pages(access, "pulls", "prs").await? {
            for payload in parse::<Vec<PullRequestPayload>>(&page)? {
                let reviews = self.reviews(access, payload.number).await?;
                pull_requests.push(payload.into_entity(access.repository_id, reviews));
            }
        }
        Ok(pull_requests)
    }

    async fn pull_request(
        &self,
        access: RepositoryAccess<'_>,
        number: i64,
    ) -> GitHubResult<PullRequest> {
        let path = format!("{}/pulls/{number}", repository_path(access));
        let payload: PullRequestPayload = self.get(access.token, &path).await?;
        let reviews = self.reviews(access, number).await?;
        Ok(payload.into_entity(access.repository_id, reviews))
    }

    async fn milestones(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<Milestone>> {
        let pages = self.stored_pages(access, "milestones", "milestones").await?;
        let milestones: Vec<MilestonePayload> = parse_pages(pages)?;
        Ok(milestones.into_iter().map(|m| m.into_entity(access.repository_id)).collect())
    }

    async fn has_releases(&self, access: RepositoryAccess<'_>) -> GitHubResult<bool> {
        let path = format!("{}/releases?per_page=1", repository_path(access));
        let releases: Value = self.get(access.token, &path).await?;
        Ok(releases.as_array().is_some_and(|releases| !releases.is_empty()))
    }

    async fn vulnerabilities(&self, access: RepositoryAccess<'_>) -> GitHubResult<Option<Value>> {
        let path = format!("{}/dependabot/alerts?state=open", repository_path(access));
        let pages = match self.transport.get_pages(access.token, &path).await {
            Err(error) if is_refused(&error) => return Ok(None),
            pages => pages?,
        };
        let alerts: Vec<AlertPayload> = parse_pages(pages)?;
        let count = |severity| alerts.iter().filter(|a| a.has_severity(severity)).count();
        Ok(Some(json!({"critical": count("critical"), "high": count("high")})))
    }
}

fn repository_path(access: RepositoryAccess<'_>) -> String {
    format!("/repos/{}", encode_path(access.full_name))
}

fn parse<T: DeserializeOwned>(payload: &[u8]) -> GitHubResult<T> {
    Ok(serde_json::from_slice(payload).context("unexpected answer from GitHub")?)
}

/// The items of all pages. Each page is dropped once it is decoded.
fn parse_pages<T: DeserializeOwned>(pages: Vec<Bytes>) -> GitHubResult<Vec<T>> {
    let mut items = Vec::new();
    for page in pages {
        items.extend(parse::<Vec<T>>(&page)?);
    }
    Ok(items)
}

/// One JSON array from several, in pieces that share the memory of the pages.
fn joined_array(pages: &[Bytes]) -> Vec<Bytes> {
    let mut pieces = vec![Bytes::from_static(b"[")];
    for page in pages {
        let array = page.trim_ascii();
        let items = array.strip_prefix(b"[").and_then(|rest| rest.strip_suffix(b"]"));
        let items = items.unwrap_or(array).trim_ascii();
        if items.is_empty() {
            continue;
        }
        if pieces.len() > 1 {
            pieces.push(Bytes::from_static(b","));
        }
        pieces.push(page.slice_ref(items));
    }
    pieces.push(Bytes::from_static(b"]"));
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_joined_into_one_array() {
        let join = |pages: &[&'static str]| {
            let pages: Vec<Bytes> =
                pages.iter().map(|page| Bytes::from_static(page.as_bytes())).collect();
            String::from_utf8_lossy(&joined_array(&pages).concat()).into_owned()
        };
        assert_eq!(join(&[]), "[]");
        assert_eq!(join(&["[]"]), "[]");
        assert_eq!(join(&["[{\"n\":1}, {\"n\":2}]\n", "[ ]", " [3]"]), "[{\"n\":1}, {\"n\":2},3]");
    }
}
