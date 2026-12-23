use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::App;
use super::metrics::{bug_count, counts, integer, list_length};
use crate::domain::delivery::{
    HIGH_BACKLOG_OPEN_ISSUES, STALE_SYNC_AFTER_DAYS, is_abandoned, is_active, review_concentration,
    risk_level,
};
use crate::domain::entities::{Repository, Timestamp, now};
use crate::domain::health::{self, HealthInputs, RepositoryHealth};
use crate::domain::metrics::{Counts, StaleItem};
use crate::domain::signals::{self, RepositorySignals};
use crate::error::AppResult;
use crate::ports::StoredMetrics;

const MANY_STALE_ITEMS: i64 = 5;
const TOP_REPOSITORIES: usize = 10;
const TOP_FINDINGS: usize = 5;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DeliveryMetrics {
    pub has_data: bool,
    pub merged_prs: i64,
    pub closed_issues: i64,
    pub merge_rate: Option<f64>,
    pub median_merge_seconds: Option<f64>,
    pub median_issue_resolution_seconds: Option<f64>,
    pub pr_size_distribution: Counts,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BacklogMetrics {
    pub has_data: bool,
    pub open_issues: i64,
    pub closed_issues: i64,
    pub open_to_closed_ratio: Option<f64>,
    pub stale_issue_count: usize,
    pub oldest_open_age_days: Option<f64>,
    pub stale_issues: Vec<StaleItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ReviewBottlenecks {
    pub has_data: bool,
    pub stale_pr_count: usize,
    pub reviewer_load_concentration: Option<f64>,
    pub stale_prs: Vec<StaleItem>,
    pub by_reviewer: Counts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MaintenanceRisk {
    pub has_data: bool,
    pub level: &'static str,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortfolioEntry {
    pub repository_id: String,
    pub full_name: String,
    pub has_data: bool,
    pub overall: Option<f64>,
    pub grade: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortfolioOverview {
    pub total_repositories: usize,
    pub scored: usize,
    pub leaderboard: Vec<PortfolioEntry>,
    pub most_active: Vec<String>,
    pub abandoned: Vec<String>,
    pub bug_heavy: Vec<String>,
}

impl App {
    pub async fn repository_health(&self, id: Uuid) -> AppResult<RepositoryHealth> {
        let repository = self.indexed(id).await?;
        self.health_of(&repository).await
    }

    async fn health_of(&self, repository: &Repository) -> AppResult<RepositoryHealth> {
        let metrics = self.ports.metrics.get(repository.id).await?;
        let signals = self.signals_of(repository).await?;
        Ok(health::score(&health_inputs(repository, metrics.as_ref(), signals), now()))
    }

    async fn signals_of(&self, repository: &Repository) -> AppResult<RepositorySignals> {
        if !repository.indexing_mode.includes_file_tree() {
            return Ok(RepositorySignals::default());
        }
        let files = self.ports.files.list_without_content(repository.id).await?;
        Ok(signals::detect(files.iter().map(|f| f.path.as_str()), repository.indexing_mode))
    }

    pub async fn delivery_metrics(&self, id: Uuid) -> AppResult<DeliveryMetrics> {
        self.indexed(id).await?;
        let Some(m) = self.ports.metrics.get(id).await? else {
            return Ok(DeliveryMetrics::default());
        };
        Ok(DeliveryMetrics {
            has_data: true,
            merged_prs: integer(&m.pr_metrics, "merged_count"),
            closed_issues: integer(&m.issue_metrics, "closed_count"),
            merge_rate: m.pr_metrics["merge_rate"].as_f64(),
            median_merge_seconds: m.pr_metrics["median_time_to_merge_seconds"].as_f64(),
            median_issue_resolution_seconds: m.issue_metrics["median_resolution_seconds"].as_f64(),
            pr_size_distribution: counts(&m.pr_metrics, "size_distribution"),
        })
    }

    pub async fn backlog_metrics(&self, id: Uuid) -> AppResult<BacklogMetrics> {
        self.indexed(id).await?;
        let Some(m) = self.ports.metrics.get(id).await? else {
            return Ok(BacklogMetrics::default());
        };
        let stale_issues = stale_items(&m.issue_metrics, "stale_issues");
        let open_issues = integer(&m.issue_metrics, "open_count");
        let closed_issues = integer(&m.issue_metrics, "closed_count");
        Ok(BacklogMetrics {
            has_data: true,
            open_issues,
            closed_issues,
            open_to_closed_ratio: (closed_issues != 0)
                .then(|| open_issues as f64 / closed_issues as f64),
            stale_issue_count: stale_issues.len(),
            oldest_open_age_days: stale_issues.iter().map(|i| i.age_days).reduce(f64::max),
            stale_issues,
        })
    }

    pub async fn review_bottlenecks(&self, id: Uuid) -> AppResult<ReviewBottlenecks> {
        self.indexed(id).await?;
        let Some(m) = self.ports.metrics.get(id).await? else {
            return Ok(ReviewBottlenecks::default());
        };
        let by_reviewer = counts(&m.pr_metrics, "by_reviewer");
        let stale_prs = stale_items(&m.pr_metrics, "stale_prs");
        Ok(ReviewBottlenecks {
            has_data: true,
            stale_pr_count: stale_prs.len(),
            reviewer_load_concentration: review_concentration(&by_reviewer),
            stale_prs,
            by_reviewer,
        })
    }

    pub async fn maintenance_risk(&self, id: Uuid) -> AppResult<MaintenanceRisk> {
        let repository = self.indexed(id).await?;
        let Some(metrics) = self.ports.metrics.get(id).await? else {
            return Ok(MaintenanceRisk {
                has_data: false,
                level: "low",
                reasons: vec!["not synced".to_owned()],
            });
        };
        let signals = self.signals_of(&repository).await?;
        let reasons = risk_reasons(&repository, &metrics, signals, now());
        Ok(MaintenanceRisk { has_data: true, level: risk_level(reasons.len()), reasons })
    }

    /// Health ranking and notable repositories, optionally of one organization.
    pub async fn portfolio(&self, organization: Option<&str>) -> AppResult<PortfolioOverview> {
        let now = now();
        let repositories = self.enabled_repositories(organization).await?;
        let all_metrics = self.ports.metrics.list_all().await?;
        let mut leaderboard = Vec::new();
        let (mut active, mut bugs, mut abandoned) = (Vec::new(), Vec::new(), Vec::new());
        for repository in &repositories {
            let metrics = all_metrics.get(&repository.id);
            let name = repository.full_name.to_string();
            // Scored without file-tree signals, which would need a query per repository.
            let inputs = health_inputs(repository, metrics, RepositorySignals::default());
            let health = health::score(&inputs, now);
            leaderboard.push(PortfolioEntry {
                repository_id: repository.id.to_string(),
                full_name: name.clone(),
                has_data: health.has_data,
                overall: health.overall,
                grade: health.grade,
            });
            if is_abandoned(repository.last_activity(), now) {
                abandoned.push(name.clone());
            }
            let Some(m) = metrics else { continue };
            if is_active(repository.last_activity(), now) {
                let volume = integer(&m.pr_metrics, "merged_count")
                    + integer(&m.issue_metrics, "closed_count");
                active.push((name.clone(), volume));
            }
            bugs.push((name, bug_count(&m.issue_metrics)));
        }
        leaderboard.sort_by(|a, b| {
            let score = |e: &PortfolioEntry| e.overall.unwrap_or(f64::NEG_INFINITY);
            score(b).total_cmp(&score(a))
        });
        abandoned.sort();
        bugs.retain(|(_, count)| *count > 0);
        Ok(PortfolioOverview {
            total_repositories: repositories.len(),
            scored: leaderboard.iter().filter(|e| e.has_data).count(),
            leaderboard,
            most_active: top_names(active),
            abandoned,
            bug_heavy: top_names(bugs),
        })
    }

    pub async fn compare_repositories(&self, ids: &[Uuid]) -> AppResult<Vec<Value>> {
        let mut rows = Vec::new();
        for id in ids {
            let repository = self.indexed(*id).await?;
            let health = self.health_of(&repository).await?;
            let delivery = self.delivery_metrics(*id).await?;
            rows.push(json!({
                "repository_id": id,
                "full_name": repository.full_name,
                "overall": health.overall,
                "grade": health.grade,
                "merge_rate": delivery.merge_rate,
                "median_merge_seconds": delivery.median_merge_seconds,
                // Known defect kept for compatibility: this is the number of closed issues.
                "open_issues": delivery.closed_issues,
            }));
        }
        Ok(rows)
    }

    pub async fn onboarding_summary(&self, id: Uuid) -> AppResult<Value> {
        let repository = self.indexed(id).await?;
        let health = self.health_of(&repository).await?;
        let summary = self.ports.metrics.get(id).await?.map(|m| m.summary).unwrap_or_default();
        let flag = |key: &str| summary[key].as_bool().unwrap_or(false);
        let findings: Vec<Value> = health
            .findings
            .iter()
            .take(TOP_FINDINGS)
            .map(|f| json!({ "severity": f.severity, "message": f.message }))
            .collect();
        Ok(json!({
            "full_name": repository.full_name,
            "description": repository.description,
            "primary_language": repository.primary_language,
            "indexing_mode": repository.indexing_mode,
            "health_grade": health.grade,
            "health_overall": health.overall,
            "has_readme": flag("has_readme"),
            "has_docs": flag("has_docs"),
            "has_openspec": flag("has_openspec"),
            "documents": integer(&summary, "documents"),
            "openspec_changes": integer(&summary, "openspec_changes"),
            "top_findings": findings,
        }))
    }
}

fn health_inputs(
    repository: &Repository,
    metrics: Option<&StoredMetrics>,
    signals: RepositorySignals,
) -> HealthInputs {
    let (issues, prs, summary) = metrics.map_or((&Value::Null, &Value::Null, &Value::Null), |m| {
        (&m.issue_metrics, &m.pr_metrics, &m.summary)
    });
    let flag = |key: &str| summary[key].as_bool().unwrap_or(false);
    HealthInputs {
        synced: metrics.is_some() && repository.is_synced(),
        has_readme: flag("has_readme"),
        has_docs: flag("has_docs"),
        has_openspec: flag("has_openspec"),
        merged_prs: integer(prs, "merged_count"),
        median_merge_seconds: prs["median_time_to_merge_seconds"].as_f64(),
        merge_rate: prs["merge_rate"].as_f64(),
        median_issue_resolution_seconds: issues["median_resolution_seconds"].as_f64(),
        open_issues: integer(issues, "open_count"),
        stale_issue_count: list_length(issues, "stale_issues"),
        open_prs: integer(prs, "open_count"),
        stale_pr_count: list_length(prs, "stale_prs"),
        last_activity: repository.last_activity(),
        signals,
    }
}

fn risk_reasons(
    repository: &Repository,
    metrics: &StoredMetrics,
    signals: RepositorySignals,
    now: Timestamp,
) -> Vec<String> {
    let stale = list_length(&metrics.issue_metrics, "stale_issues")
        + list_length(&metrics.pr_metrics, "stale_prs");
    let sync_is_old =
        repository.last_synced_at.is_some_and(|at| (now - at).num_days() >= STALE_SYNC_AFTER_DAYS);
    let large_backlog = integer(&metrics.issue_metrics, "open_count") >= HIGH_BACKLOG_OPEN_ISSUES;
    [
        (repository.archived, "archived but still enabled".to_owned()),
        (signals.has_ci == Some(false), "no CI configured".to_owned()),
        (signals.has_tests == Some(false), "no tests detected".to_owned()),
        (stale >= MANY_STALE_ITEMS, format!("{stale} stale open items")),
        (sync_is_old, "stale last sync".to_owned()),
        (large_backlog, "high open-issue backlog".to_owned()),
    ]
    .into_iter()
    .filter(|(applies, _)| *applies)
    .map(|(_, reason)| reason)
    .collect()
}

fn stale_items(metrics: &Value, key: &str) -> Vec<StaleItem> {
    serde_json::from_value(metrics[key].clone()).unwrap_or_default()
}

fn top_names(mut items: Vec<(String, i64)>) -> Vec<String> {
    items.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    items.into_iter().take(TOP_REPOSITORIES).map(|(name, _)| name).collect()
}
