//! Recomputing a repository's stored metrics, and reading them back.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::App;
use crate::domain::delivery::bug_label_count;
use crate::domain::entities::{MetricsSnapshot, Repository, now};
use crate::domain::enums::DocumentType;
use crate::domain::health::{self, HealthInputs};
use crate::domain::metrics::{
    Counts, DEFAULT_STALE_DAYS, IssueMetrics, PullRequestMetrics, issue_metrics,
    pull_request_metrics,
};
use crate::domain::signals::RepositorySignals;
use crate::error::AppResult;
use crate::ports::{StoredMetrics, WorkItemFilter};

/// Facts only a full sync asks GitHub for. `None` keeps the stored value.
#[derive(Debug, Clone, Default)]
pub(super) struct RemoteFacts {
    pub has_releases: Option<bool>,
    pub vulnerabilities: Option<Value>,
}

impl App {
    /// Recompute metrics and summary, and record today's snapshot.
    pub(super) async fn recompute_metrics(
        &self,
        repository: &Repository,
        facts: RemoteFacts,
    ) -> AppResult<()> {
        let id = repository.id;
        let computed_at = now();
        let facts = self.with_stored_facts(repository, facts).await?;
        let issues = self.ports.issues.list(id, WorkItemFilter::default()).await?;
        let prs = self.ports.pull_requests.list(id, WorkItemFilter::default()).await?;
        let documents = self.ports.documents.list_without_content(id).await?;
        let openspec_changes = self.ports.openspec.list_by_repository(id).await?.len();

        let issues = issue_metrics(&issues, computed_at, DEFAULT_STALE_DAYS);
        let prs = pull_request_metrics(&prs, computed_at, DEFAULT_STALE_DAYS);
        let kinds: HashSet<DocumentType> = documents.iter().map(|d| d.kind).collect();
        let has_readme = kinds.contains(&DocumentType::Readme);
        let has_docs = kinds.contains(&DocumentType::Docs);
        let has_openspec = openspec_changes > 0 || kinds.contains(&DocumentType::OpenSpec);
        let summary = json!({
            "full_name": repository.full_name,
            "description": repository.description,
            "primary_language": repository.primary_language,
            "default_branch": repository.default_branch,
            "indexing_mode": repository.indexing_mode,
            "has_readme": has_readme,
            "has_docs": has_docs,
            "has_openspec": has_openspec,
            "documents": documents.len(),
            "openspec_changes": openspec_changes,
            "open_issues": issues.open_count,
            "closed_issues": issues.closed_count,
            "open_prs": prs.open_count,
            "merged_prs": prs.merged_count,
            "avg_issue_resolution_seconds": issues.avg_resolution_seconds,
            "avg_pr_merge_seconds": prs.avg_time_to_merge_seconds,
            "has_releases": facts.has_releases,
            "vulnerabilities": facts.vulnerabilities,
        });
        let stored = StoredMetrics {
            issue_metrics: serde_json::to_value(&issues).map_err(anyhow::Error::from)?,
            pr_metrics: serde_json::to_value(&prs).map_err(anyhow::Error::from)?,
            summary,
            computed_at,
        };
        self.ports.metrics.save(id, &stored).await?;

        let inputs = HealthInputs {
            synced: repository.is_synced(),
            has_readme,
            has_docs,
            has_openspec,
            merged_prs: prs.merged_count,
            median_merge_seconds: prs.median_time_to_merge_seconds,
            merge_rate: prs.merge_rate,
            median_issue_resolution_seconds: issues.median_resolution_seconds,
            open_issues: issues.open_count,
            stale_issue_count: issues.stale_issues.len() as i64,
            open_prs: prs.open_count,
            stale_pr_count: prs.stale_prs.len() as i64,
            last_activity: repository.last_activity(),
            // The trend is scored like the portfolio, without reading the file tree.
            signals: RepositorySignals::default(),
        };
        let health = health::score(&inputs, computed_at).overall;
        self.record_snapshot(repository, &issues, &prs, health, &stored).await
    }

    async fn with_stored_facts(
        &self,
        repository: &Repository,
        mut facts: RemoteFacts,
    ) -> AppResult<RemoteFacts> {
        if facts.has_releases.is_some() && facts.vulnerabilities.is_some() {
            return Ok(facts);
        }
        let Some(stored) = self.ports.metrics.get(repository.id).await? else { return Ok(facts) };
        facts.has_releases = facts.has_releases.or(stored.summary["has_releases"].as_bool());
        facts.vulnerabilities = facts
            .vulnerabilities
            .or_else(|| Some(stored.summary["vulnerabilities"].clone()).filter(|v| !v.is_null()));
        Ok(facts)
    }

    async fn record_snapshot(
        &self,
        repository: &Repository,
        issues: &IssueMetrics,
        prs: &PullRequestMetrics,
        health_overall: Option<f64>,
        stored: &StoredMetrics,
    ) -> AppResult<()> {
        let snapshot = MetricsSnapshot {
            repository_id: repository.id,
            captured_on: stored.computed_at.date_naive(),
            captured_at: stored.computed_at,
            open_issues: issues.open_count,
            closed_issues: issues.closed_count,
            open_prs: prs.open_count,
            merged_prs: prs.merged_count,
            median_cycle_seconds: issues.median_resolution_seconds,
            health_overall,
        };
        Ok(self.ports.metrics_history.record(&snapshot).await?)
    }
}

// Stored metrics may come from an older release, so missing fields read as empty.

pub(super) fn integer(metrics: &Value, key: &str) -> i64 {
    metrics[key].as_i64().unwrap_or(0)
}

pub(super) fn list_length(metrics: &Value, key: &str) -> i64 {
    metrics[key].as_array().map_or(0, Vec::len) as i64
}

pub(super) fn counts(metrics: &Value, key: &str) -> Counts {
    serde_json::from_value(metrics[key].clone()).unwrap_or_default()
}

pub(super) fn bug_count(issue_metrics: &Value) -> i64 {
    bug_label_count(&counts(issue_metrics, "by_label"))
}
