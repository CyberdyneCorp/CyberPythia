use std::collections::BTreeSet;

use serde_json::{Value, json};
use uuid::Uuid;

use super::App;
use super::metrics::{bug_count, integer};
use crate::domain::entities::{Repository, iso_format};
use crate::domain::enums::DocumentType;
use crate::domain::text::round_to;
use crate::error::AppResult;

const MAX_TOPICS: usize = 20;

/// Capabilities of one repository, plus the parts the organization totals need.
struct Capabilities {
    names: BTreeSet<String>,
    open_bugs: i64,
    report: Value,
}

impl App {
    pub async fn repository_capabilities(&self, full_name: &str) -> AppResult<Value> {
        let repository = self.indexed_by_name(full_name).await?;
        Ok(self.capabilities_of(&repository).await?.report)
    }

    pub async fn repository_capabilities_by_id(&self, id: Uuid) -> AppResult<Value> {
        let repository = self.indexed(id).await?;
        Ok(self.capabilities_of(&repository).await?.report)
    }

    pub async fn organization_capabilities(&self, organization: &str) -> AppResult<Value> {
        let mut names = BTreeSet::new();
        let mut open_bugs = 0;
        let mut projects = Vec::new();
        for repository in self.enabled_repositories(Some(organization)).await? {
            let capabilities = self.capabilities_of(&repository).await?;
            names.extend(capabilities.names);
            open_bugs += capabilities.open_bugs;
            projects.push(capabilities.report);
        }
        Ok(json!({
            "organization": organization,
            "repositories": projects.len(),
            "capabilities": names,
            "total_open_bugs": open_bugs,
            "projects": projects,
        }))
    }

    /// Repositories of an organization with and without OpenSpec content.
    pub async fn organization_openspec_coverage(&self, organization: &str) -> AppResult<Value> {
        let repositories = self.enabled_repositories(Some(organization)).await?;
        let (mut with, mut without) = (Vec::new(), Vec::new());
        for repository in &repositories {
            let changes = self.ports.openspec.list_by_repository(repository.id).await?.len();
            let has_openspec = changes > 0 || self.has_openspec_document(repository.id).await?;
            let brief = json!({
                "repository_id": repository.id,
                "full_name": repository.full_name,
                "primary_language": repository.primary_language,
                "openspec_changes": changes,
                "last_synced_at": repository.last_synced_at.map(iso_format),
            });
            if has_openspec { with.push(brief) } else { without.push(brief) }
        }
        let coverage = if repositories.is_empty() {
            0.0
        } else {
            round_to(with.len() as f64 / repositories.len() as f64, 3)
        };
        Ok(json!({
            "organization": organization,
            "total": repositories.len(),
            "with_openspec": with,
            "without_openspec": without,
            "coverage": coverage,
        }))
    }

    async fn has_openspec_document(&self, repository_id: Uuid) -> AppResult<bool> {
        let documents = self.ports.documents.list_without_content(repository_id).await?;
        Ok(documents.iter().any(|d| d.kind == DocumentType::OpenSpec))
    }

    async fn capabilities_of(&self, repository: &Repository) -> AppResult<Capabilities> {
        let changes = self.ports.openspec.list_by_repository(repository.id).await?;
        let documents = self.ports.documents.list_without_content(repository.id).await?;
        let metrics = self.ports.metrics.get(repository.id).await?;
        let (issues, prs) = metrics.map(|m| (m.issue_metrics, m.pr_metrics)).unwrap_or_default();

        let names: BTreeSet<String> =
            changes.iter().flat_map(|c| c.affected_specs.iter().cloned()).collect();
        let topics: Vec<&str> = documents
            .iter()
            .map(|d| d.title.as_str())
            .filter(|title| !title.is_empty())
            .take(MAX_TOPICS)
            .collect();
        let open_bugs = bug_count(&issues);
        let report = json!({
            "full_name": repository.full_name,
            "description": repository.description,
            "primary_language": repository.primary_language,
            "capabilities": names,
            "openspec_changes": changes.len(),
            "documentation_topics": topics,
            "documents": documents.len(),
            "issues": {
                "open": integer(&issues, "open_count"),
                "closed": integer(&issues, "closed_count"),
                "bugs": open_bugs,
            },
            "pull_requests": {
                "open": integer(&prs, "open_count"),
                "merged": integer(&prs, "merged_count"),
            },
        });
        Ok(Capabilities { names, open_bugs, report })
    }
}
