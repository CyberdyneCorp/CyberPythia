use chrono::Duration;
use serde::Serialize;
use uuid::Uuid;

use super::App;
use crate::domain::delivery::{
    Percentiles, aging_buckets, backlog_forecast, bus_factor, percentiles, work_mix,
};
use crate::domain::entities::{
    Issue, MetricsSnapshot, Milestone, Repository, Timestamp, now, seconds_between,
};
use crate::domain::enums::{IssueState, PullRequestState};
use crate::domain::metrics::Counts;
use crate::domain::text::round1;
use crate::error::AppResult;
use crate::ports::{StoredMetrics, WorkItemFilter};

const SECONDS_PER_DAY: f64 = 86_400.0;
const HISTORY_DAYS: usize = 180;
const INSUFFICIENT_HISTORY: &str = "insufficient history";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowMetrics {
    pub has_data: bool,
    pub resolution_seconds: Percentiles,
    pub merge_seconds: Percentiles,
    pub wip_issues: usize,
    pub wip_prs: usize,
    pub issue_aging: Counts,
    pub pr_aging: Counts,
    pub untriaged_issues: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrendPoint {
    pub date: String,
    pub closed_issues: i64,
    pub open_issues: i64,
    pub net_flow: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThroughputTrend {
    pub has_data: bool,
    pub points: Vec<TrendPoint>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BacklogForecast {
    pub has_data: bool,
    pub open_issues: i64,
    pub close_rate_per_day: Option<f64>,
    pub projected_days_to_clear: Option<f64>,
    pub projected_clear_date: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WorkMix {
    pub has_data: bool,
    pub distribution: Counts,
    pub bug_ratio: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct QualitySignals {
    pub has_data: bool,
    pub bug_ratio: Option<f64>,
    pub reopened_rate: Option<f64>,
    pub first_response_seconds: Option<Percentiles>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MilestoneProgress {
    pub number: i64,
    pub title: String,
    pub state: String,
    pub percent_complete: Option<f64>,
    pub open_issues: i64,
    pub closed_issues: i64,
    pub due_on: Option<String>,
    pub projected_completion: Option<String>,
    pub at_risk: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TeamLoad {
    pub has_data: bool,
    pub open_by_assignee: Counts,
    pub reviews_by_reviewer: Counts,
    pub bus_factor: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScorecardEntry {
    pub repository_id: String,
    pub full_name: String,
    pub has_data: bool,
    pub median_cycle_days: Option<f64>,
    /// Direction of the number of open issues: `up`, `down` or `flat`.
    pub throughput_direction: Option<&'static str>,
    pub backlog_shrinking: Option<bool>,
    pub at_risk_milestones: usize,
}

impl App {
    pub async fn delivery_flow(&self, id: Uuid) -> AppResult<FlowMetrics> {
        self.indexed(id).await?;
        let now = now();
        let issues = self.ports.issues.list(id, WorkItemFilter::default()).await?;
        let prs = self.ports.pull_requests.list(id, WorkItemFilter::default()).await?;
        if issues.is_empty() && prs.is_empty() {
            return Ok(FlowMetrics {
                has_data: false,
                resolution_seconds: percentiles(&[]),
                merge_seconds: percentiles(&[]),
                wip_issues: 0,
                wip_prs: 0,
                issue_aging: Counts::new(),
                pr_aging: Counts::new(),
                untriaged_issues: 0,
            });
        }
        let resolution: Vec<f64> = issues.iter().filter_map(Issue::resolution_seconds).collect();
        let merges: Vec<f64> = prs.iter().filter_map(|p| p.time_to_merge_seconds()).collect();
        let open_issues: Vec<&Issue> =
            issues.iter().filter(|i| i.state == IssueState::Open).collect();
        let open_prs: Vec<_> = prs.iter().filter(|p| p.state == PullRequestState::Open).collect();
        let issue_ages: Vec<f64> = open_issues.iter().filter_map(|i| i.age_seconds(now)).collect();
        let pr_ages: Vec<f64> = open_prs
            .iter()
            .filter_map(|p| p.created_at)
            .map(|created| seconds_between(created, now))
            .collect();
        Ok(FlowMetrics {
            has_data: true,
            resolution_seconds: percentiles(&resolution),
            merge_seconds: percentiles(&merges),
            wip_issues: open_issues.len(),
            wip_prs: open_prs.len(),
            issue_aging: aging_buckets(&issue_ages),
            pr_aging: aging_buckets(&pr_ages),
            untriaged_issues: open_issues
                .iter()
                .filter(|i| i.labels.is_empty() || i.assignees.is_empty())
                .count(),
        })
    }

    pub async fn throughput_trend(&self, id: Uuid) -> AppResult<ThroughputTrend> {
        self.indexed(id).await?;
        let points = trend(&self.history(id).await?);
        Ok(ThroughputTrend {
            has_data: !points.is_empty(),
            reason: points.is_empty().then(|| INSUFFICIENT_HISTORY.to_owned()),
            points,
        })
    }

    pub async fn backlog_forecast(&self, id: Uuid) -> AppResult<BacklogForecast> {
        self.indexed(id).await?;
        let points = trend(&self.history(id).await?);
        let Some(latest) = points.last() else {
            return Ok(BacklogForecast {
                has_data: false,
                open_issues: 0,
                close_rate_per_day: None,
                projected_days_to_clear: None,
                projected_clear_date: None,
                reason: Some(INSUFFICIENT_HISTORY.to_owned()),
            });
        };
        let forecast = backlog_forecast(latest.open_issues, &closed(&points), 1);
        Ok(BacklogForecast {
            has_data: true,
            open_issues: latest.open_issues,
            close_rate_per_day: forecast.close_rate_per_day,
            projected_days_to_clear: forecast.projected_days,
            projected_clear_date: forecast
                .projected_days
                .and_then(|days| after_days(now(), days))
                .map(iso_date),
            reason: forecast.reason,
        })
    }

    pub async fn work_mix(&self, id: Uuid) -> AppResult<WorkMix> {
        self.indexed(id).await?;
        let issues = self.ports.issues.list(id, WorkItemFilter::default()).await?;
        if issues.is_empty() {
            return Ok(WorkMix::default());
        }
        let distribution = work_mix(issues.iter().map(|i| &i.labels));
        let bug_ratio = Some(distribution["bug"] as f64 / issues.len() as f64);
        Ok(WorkMix { has_data: true, distribution, bug_ratio })
    }

    pub async fn quality_signals(&self, id: Uuid) -> AppResult<QualitySignals> {
        self.indexed(id).await?;
        let issues = self.ports.issues.list(id, WorkItemFilter::default()).await?;
        if issues.is_empty() {
            return Ok(QualitySignals::default());
        }
        let total = issues.len() as f64;
        let bugs = work_mix(issues.iter().map(|i| &i.labels))["bug"];
        let reopened = issues.iter().filter(|i| i.reopened_count > 0).count();
        let responses: Vec<f64> = issues.iter().filter_map(Issue::first_response_seconds).collect();
        Ok(QualitySignals {
            has_data: true,
            bug_ratio: Some(bugs as f64 / total),
            reopened_rate: Some(reopened as f64 / total),
            first_response_seconds: (!responses.is_empty()).then(|| percentiles(&responses)),
        })
    }

    pub async fn milestone_progress(&self, id: Uuid) -> AppResult<Vec<MilestoneProgress>> {
        self.indexed(id).await?;
        let now = now();
        let milestones = self.ports.milestones.list_by_repository(id).await?;
        let rate = close_rate(&trend(&self.history(id).await?));
        Ok(milestones
            .into_iter()
            .map(|m| {
                let projected = projected_completion(&m, rate, now);
                MilestoneProgress {
                    percent_complete: m.percent_complete(),
                    due_on: m.due_on.map(iso_date),
                    at_risk: is_at_risk(&m, projected),
                    projected_completion: projected.map(iso_date),
                    number: m.number,
                    title: m.title,
                    state: m.state,
                    open_issues: m.open_issues,
                    closed_issues: m.closed_issues,
                }
            })
            .collect())
    }

    pub async fn team_load(&self, id: Uuid) -> AppResult<TeamLoad> {
        self.indexed(id).await?;
        let issues = self.ports.issues.list(id, WorkItemFilter::default()).await?;
        let prs = self.ports.pull_requests.list(id, WorkItemFilter::default()).await?;
        if issues.is_empty() && prs.is_empty() {
            return Ok(TeamLoad::default());
        }
        let open = issues.iter().filter(|i| i.state == IssueState::Open);
        let authors = prs.iter().filter_map(|p| p.author.as_ref()).filter(|a| !a.is_empty());
        Ok(TeamLoad {
            has_data: true,
            open_by_assignee: most_first(open.flat_map(|i| &i.assignees)),
            reviews_by_reviewer: most_first(prs.iter().flat_map(|p| &p.reviewers)),
            bus_factor: bus_factor(&most_first(authors)),
        })
    }

    /// Delivery summary of every enabled repository, from a fixed number of queries.
    pub async fn delivery_scorecard(
        &self,
        organization: Option<&str>,
    ) -> AppResult<Vec<ScorecardEntry>> {
        let now = now();
        let repositories = self.enabled_repositories(organization).await?;
        let metrics = self.ports.metrics.list_all().await?;
        let history = self.ports.metrics_history.list_all().await?;
        let milestones = self.ports.milestones.list_all().await?;
        Ok(repositories
            .iter()
            .map(|r| {
                scorecard_entry(
                    r,
                    metrics.get(&r.id),
                    history.get(&r.id).map_or(&[], Vec::as_slice),
                    milestones.get(&r.id).map_or(&[], Vec::as_slice),
                    now,
                )
            })
            .collect())
    }

    /// The first snapshots of a repository, oldest first.
    async fn history(&self, id: Uuid) -> AppResult<Vec<MetricsSnapshot>> {
        let mut snapshots = self.ports.metrics_history.list_by_repository(id).await?;
        snapshots.truncate(HISTORY_DAYS);
        Ok(snapshots)
    }
}

fn scorecard_entry(
    repository: &Repository,
    metrics: Option<&StoredMetrics>,
    history: &[MetricsSnapshot],
    milestones: &[Milestone],
    now: Timestamp,
) -> ScorecardEntry {
    let median = metrics.and_then(|m| m.issue_metrics["median_resolution_seconds"].as_f64());
    let points = trend(history);
    let rate = close_rate(&points);
    ScorecardEntry {
        repository_id: repository.id.to_string(),
        full_name: repository.full_name.to_string(),
        has_data: metrics.is_some(),
        median_cycle_days: median.map(|seconds| round1(seconds / SECONDS_PER_DAY)),
        throughput_direction: direction(history),
        backlog_shrinking: points.last().map(|latest| {
            backlog_forecast(latest.open_issues, &closed(&points), 1).projected_days.is_some()
        }),
        at_risk_milestones: milestones
            .iter()
            .filter(|m| is_at_risk(m, projected_completion(m, rate, now)))
            .count(),
    }
}

/// Changes between consecutive snapshots. Empty when there are fewer than two.
fn trend(history: &[MetricsSnapshot]) -> Vec<TrendPoint> {
    history
        .windows(2)
        .map(|pair| TrendPoint {
            date: pair[1].captured_on.to_string(),
            closed_issues: (pair[1].closed_issues - pair[0].closed_issues).max(0),
            open_issues: pair[1].open_issues,
            net_flow: pair[1].open_issues - pair[0].open_issues,
        })
        .collect()
}

fn closed(points: &[TrendPoint]) -> Vec<i64> {
    points.iter().map(|p| p.closed_issues).collect()
}

/// Issues closed per day, if any were.
fn close_rate(points: &[TrendPoint]) -> Option<f64> {
    let total: i64 = points.iter().map(|p| p.closed_issues).sum();
    (total > 0).then(|| total as f64 / points.len() as f64)
}

fn projected_completion(m: &Milestone, rate: Option<f64>, now: Timestamp) -> Option<Timestamp> {
    if m.open_issues == 0 {
        return Some(now);
    }
    after_days(now, m.open_issues as f64 / rate?)
}

fn is_at_risk(milestone: &Milestone, projected: Option<Timestamp>) -> bool {
    milestone.open_issues != 0
        && matches!((projected, milestone.due_on), (Some(at), Some(due)) if at > due)
}

/// `None` when the result is outside the calendar.
fn after_days(from: Timestamp, days: f64) -> Option<Timestamp> {
    from.checked_add_signed(Duration::microseconds((days * SECONDS_PER_DAY * 1e6) as i64))
}

fn iso_date(at: Timestamp) -> String {
    at.date_naive().to_string()
}

fn direction(history: &[MetricsSnapshot]) -> Option<&'static str> {
    let [first, .., last] = history else { return None };
    Some(match last.open_issues.cmp(&first.open_issues) {
        std::cmp::Ordering::Less => "down",
        std::cmp::Ordering::Greater => "up",
        std::cmp::Ordering::Equal => "flat",
    })
}

fn most_first<'a>(names: impl Iterator<Item = &'a String>) -> Counts {
    let mut counts = Counts::new();
    for name in names {
        *counts.entry(name.clone()).or_default() += 1;
    }
    counts.sort_by(|_, a, _, b| b.cmp(a));
    counts
}
