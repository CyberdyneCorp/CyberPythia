use std::collections::HashMap;
use std::str::FromStr;

use chrono::Duration;
use serde_json::{Value, json};
use uuid::Uuid;

use super::App;
use crate::domain::entities::{Issue, PullRequest, Repository, Timestamp, iso_format, now};
use crate::domain::org_scope::is_unrestricted;
use crate::domain::text::{round_to, words};
use crate::error::{AppError, AppResult};
use crate::ports::{SearchScope, WorkItemFilter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    Documents,
    Code,
    Issues,
}

impl FromStr for SearchKind {
    type Err = AppError;

    fn from_str(kind: &str) -> AppResult<Self> {
        match kind {
            "docs" => Ok(Self::Documents),
            "code" => Ok(Self::Code),
            "issues" => Ok(Self::Issues),
            _ => Err(AppError::InvalidArgument(format!(
                "unknown search kind '{kind}' (expected docs|code|issues)"
            ))),
        }
    }
}

/// A result with the value it is ordered by.
type Ranked<K> = (K, Value);

impl App {
    /// Search every accessible repository, or those of one organization.
    pub async fn search_everywhere(
        &self,
        query: &str,
        kind: SearchKind,
        organization: Option<&str>,
        limit: usize,
    ) -> AppResult<Vec<Value>> {
        let repositories = self.enabled_repositories(organization).await?;
        if kind == SearchKind::Issues {
            return self.search_issues(query, &repositories, limit).await;
        }
        let names: HashMap<Uuid, String> =
            repositories.iter().map(|r| (r.id, r.full_name.to_string())).collect();
        let name = |id: Uuid| names.get(&id).cloned().unwrap_or_else(|| id.to_string());
        // Semantic search does not go through the repository store, so the organization
        // scope has to be applied here.
        let ids: Vec<Uuid> = names.keys().copied().collect();
        let scope = if organization.is_none() && is_unrestricted() {
            SearchScope::Everything
        } else {
            SearchScope::Repositories(&ids)
        };
        let limit = limit as i64;
        if kind == SearchKind::Documents {
            let matches = self.ports.embeddings.search_documents(scope, query, limit).await?;
            return Ok(matches
                .into_iter()
                .map(|m| {
                    json!({
                        "repository_id": m.repository_id,
                        "full_name": name(m.repository_id),
                        "path": m.path,
                        "title": m.title,
                        "excerpt": m.excerpt,
                        "score": round_to(m.score, 3),
                    })
                })
                .collect());
        }
        let matches = self.ports.embeddings.search_code(scope, query, limit).await?;
        Ok(matches
            .into_iter()
            .map(|m| {
                json!({
                    "repository_id": m.repository_id,
                    "full_name": name(m.repository_id),
                    "path": m.path,
                    "symbol": m.symbol_name,
                    "start_line": m.start_line,
                    "excerpt": m.excerpt,
                    "score": round_to(m.score, 3),
                })
            })
            .collect())
    }

    async fn search_issues(
        &self,
        query: &str,
        repositories: &[Repository],
        limit: usize,
    ) -> AppResult<Vec<Value>> {
        let query = query.to_lowercase();
        let terms: Vec<&str> = words(&query).collect();
        let mut hits: Vec<Ranked<usize>> = Vec::new();
        for repository in repositories {
            for issue in self.ports.issues.list(repository.id, WorkItemFilter::default()).await? {
                let text = format!(
                    "{} {} {}",
                    issue.title,
                    issue.body.as_deref().unwrap_or_default(),
                    issue.labels.join(" ")
                )
                .to_lowercase();
                let score: usize = terms.iter().map(|term| text.matches(term).count()).sum();
                if score > 0 {
                    let hit = json!({
                        "repository_id": repository.id,
                        "full_name": repository.full_name,
                        "number": issue.number,
                        "title": issue.title,
                        "state": issue.state,
                        "labels": issue.labels,
                        "score": score,
                    });
                    hits.push((score, hit));
                }
            }
        }
        Ok(highest(hits, limit))
    }

    /// Rank repositories against words of their name, description and language.
    pub async fn find_repositories(&self, query: &str, limit: usize) -> AppResult<Vec<Value>> {
        let query = query.to_lowercase();
        let terms: Vec<&str> = words(&query).collect();
        let repositories = self.enabled_repositories(None).await?;
        let mut scored: Vec<(u32, String, &Repository)> = repositories
            .iter()
            .map(|r| (match_score(r, &terms), r.full_name.as_str().to_lowercase(), r))
            .filter(|(score, ..)| *score > 0)
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        Ok(scored.into_iter().take(limit).map(|(_, _, r)| brief(r)).collect())
    }

    /// Open issues without activity for `threshold_days`, oldest first.
    pub async fn find_stale_issues(
        &self,
        organization: Option<&str>,
        threshold_days: i64,
        limit: usize,
    ) -> AppResult<Vec<Value>> {
        let now = now();
        let mut stale = Vec::new();
        for repository in self.enabled_repositories(organization).await? {
            let issues = self.ports.issues.list(repository.id, WorkItemFilter::OPEN).await?;
            stale.extend(issues.into_iter().filter_map(|issue: Issue| {
                let at = stale_since(issue.updated_at.or(issue.created_at), now, threshold_days)?;
                let item = json!({
                    "repository_id": repository.id,
                    "full_name": repository.full_name,
                    "number": issue.number,
                    "title": issue.title,
                    "labels": issue.labels,
                    "updated_at": iso_format(at),
                    "stale_days": (now - at).num_days(),
                });
                Some((at, item))
            }));
        }
        Ok(lowest(stale, limit))
    }

    /// Open pull requests without activity for `threshold_days`, oldest first.
    pub async fn find_stale_pull_requests(
        &self,
        organization: Option<&str>,
        threshold_days: i64,
        limit: usize,
    ) -> AppResult<Vec<Value>> {
        let now = now();
        let mut stale = Vec::new();
        for repository in self.enabled_repositories(organization).await? {
            let prs = self.ports.pull_requests.list(repository.id, WorkItemFilter::OPEN).await?;
            stale.extend(prs.into_iter().filter_map(|pr: PullRequest| {
                let at = stale_since(pr.updated_at.or(pr.created_at), now, threshold_days)?;
                let item = json!({
                    "repository_id": repository.id,
                    "full_name": repository.full_name,
                    "number": pr.number,
                    "title": pr.title,
                    "author": pr.author,
                    "updated_at": iso_format(at),
                    "stale_days": (now - at).num_days(),
                });
                Some((at, item))
            }));
        }
        Ok(lowest(stale, limit))
    }

    /// Latest syncs, issue updates and pull-request updates.
    pub async fn recent_activity(
        &self,
        organization: Option<&str>,
        limit: usize,
    ) -> AppResult<Value> {
        let (mut synced, mut issues, mut prs) = (Vec::new(), Vec::new(), Vec::new());
        for repository in self.enabled_repositories(organization).await? {
            let (id, full_name) = (repository.id, &repository.full_name);
            if let Some(at) = repository.last_synced_at {
                let item = json!({
                    "repository_id": id,
                    "full_name": full_name,
                    "last_synced_at": iso_format(at),
                });
                synced.push((at, item));
            }
            let listed = self.ports.issues.list(id, WorkItemFilter::default()).await?;
            issues.extend(listed.into_iter().filter_map(|issue| {
                let at = issue.updated_at?;
                let item = json!({
                    "repository_id": id,
                    "full_name": full_name,
                    "number": issue.number,
                    "title": issue.title,
                    "state": issue.state,
                    "updated_at": iso_format(at),
                });
                Some((at, item))
            }));
            let listed = self.ports.pull_requests.list(id, WorkItemFilter::default()).await?;
            prs.extend(listed.into_iter().filter_map(|pr| {
                let at = pr.updated_at?;
                let item = json!({
                    "repository_id": id,
                    "full_name": full_name,
                    "number": pr.number,
                    "title": pr.title,
                    "state": pr.state,
                    "merged": pr.merged,
                    "updated_at": iso_format(at),
                });
                Some((at, item))
            }));
        }
        Ok(json!({
            "recently_synced": highest(synced, limit),
            "recent_issues": highest(issues, limit),
            "recent_pull_requests": highest(prs, limit),
        }))
    }
}

fn highest<K: Ord>(mut items: Vec<Ranked<K>>, limit: usize) -> Vec<Value> {
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().take(limit).map(|(_, item)| item).collect()
}

fn lowest<K: Ord>(mut items: Vec<Ranked<K>>, limit: usize) -> Vec<Value> {
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items.into_iter().take(limit).map(|(_, item)| item).collect()
}

fn stale_since(
    activity: Option<Timestamp>,
    now: Timestamp,
    threshold_days: i64,
) -> Option<Timestamp> {
    activity.filter(|at| *at < now - Duration::days(threshold_days))
}

fn match_score(repository: &Repository, terms: &[&str]) -> u32 {
    let lower = |text: Option<&str>| text.unwrap_or_default().to_lowercase();
    let full_name = lower(Some(repository.full_name.as_str()));
    let name = lower(Some(repository.full_name.name()));
    let description = lower(repository.description.as_deref());
    let language = lower(repository.primary_language.as_deref());
    let score = |term: &str| {
        let name_score = if term == name || term == full_name {
            100
        } else if name.contains(term) {
            10
        } else if full_name.contains(term) {
            5
        } else {
            0
        };
        name_score
            + if description.contains(term) { 2 } else { 0 }
            + u32::from(language.contains(term))
    };
    terms.iter().map(|term| score(term)).sum()
}

fn brief(repository: &Repository) -> Value {
    json!({
        "repository_id": repository.id,
        "full_name": repository.full_name,
        "description": repository.description,
        "primary_language": repository.primary_language,
        "indexing_mode": repository.indexing_mode,
        "last_synced_at": repository.last_synced_at.map(iso_format),
    })
}
