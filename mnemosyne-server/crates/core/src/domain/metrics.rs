//! Issue and pull-request metrics. Metrics over an empty population are `None`, never zero.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::entities::{Issue, PullRequest, Timestamp};
use super::enums::{IssueState, PullRequestState};
use super::text::round1;

pub const DEFAULT_STALE_DAYS: i64 = 30;
const SECONDS_PER_DAY: f64 = 86_400.0;

/// Counts by name, in order of first appearance.
pub type Counts = IndexMap<String, i64>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StaleItem {
    pub number: i64,
    pub title: String,
    pub age_days: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueMetrics {
    pub total: i64,
    pub open_count: i64,
    pub closed_count: i64,
    pub avg_resolution_seconds: Option<f64>,
    pub median_resolution_seconds: Option<f64>,
    pub open_age_seconds_avg: Option<f64>,
    pub stale_issues: Vec<StaleItem>,
    pub by_label: Counts,
    pub by_assignee: Counts,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequestMetrics {
    pub total: i64,
    pub open_count: i64,
    pub merged_count: i64,
    pub avg_time_to_merge_seconds: Option<f64>,
    pub median_time_to_merge_seconds: Option<f64>,
    pub avg_time_to_first_review_seconds: Option<f64>,
    /// Merged share of all finished pull requests.
    pub merge_rate: Option<f64>,
    pub size_distribution: Counts,
    pub stale_prs: Vec<StaleItem>,
    pub by_author: Counts,
    pub by_reviewer: Counts,
}

pub fn issue_metrics(issues: &[Issue], now: Timestamp, stale_days: i64) -> IssueMetrics {
    let open: Vec<&Issue> = issues.iter().filter(|i| i.state == IssueState::Open).collect();
    let resolution: Vec<f64> = issues.iter().filter_map(Issue::resolution_seconds).collect();
    let ages: Vec<f64> = open.iter().filter_map(|i| i.age_seconds(now)).collect();
    let stale = open
        .iter()
        .filter(|i| i.is_stale(now, stale_days))
        .filter_map(|i| Some(stale_item(i.number, &i.title, i.age_seconds(now)?)));
    IssueMetrics {
        total: count(issues),
        open_count: count(&open),
        closed_count: count(issues) - count(&open),
        avg_resolution_seconds: mean(&resolution),
        median_resolution_seconds: median(&resolution),
        open_age_seconds_avg: mean(&ages),
        stale_issues: oldest_first(stale),
        by_label: tally(issues.iter().flat_map(|i| &i.labels).map(String::as_str)),
        by_assignee: tally(issues.iter().flat_map(|i| &i.assignees).map(String::as_str)),
    }
}

pub fn pull_request_metrics(
    prs: &[PullRequest],
    now: Timestamp,
    stale_days: i64,
) -> PullRequestMetrics {
    let open: Vec<&PullRequest> =
        prs.iter().filter(|p| p.state == PullRequestState::Open).collect();
    let merged = prs.iter().filter(|p| p.merged).count();
    let finished = prs.len() - open.len();
    let merge_times: Vec<f64> = prs.iter().filter_map(PullRequest::time_to_merge_seconds).collect();
    let review_times: Vec<f64> =
        prs.iter().filter_map(PullRequest::time_to_first_review_seconds).collect();
    let stale = open.iter().filter(|p| p.is_stale(now, stale_days)).filter_map(|p| {
        Some(stale_item(p.number, &p.title, super::entities::seconds_between(p.created_at?, now)))
    });
    PullRequestMetrics {
        total: count(prs),
        open_count: count(&open),
        merged_count: merged as i64,
        avg_time_to_merge_seconds: mean(&merge_times),
        median_time_to_merge_seconds: median(&merge_times),
        avg_time_to_first_review_seconds: mean(&review_times),
        merge_rate: (finished > 0).then(|| merged as f64 / finished as f64),
        size_distribution: tally(prs.iter().map(|p| size_bucket(p.total_changed_lines()))),
        stale_prs: oldest_first(stale),
        by_author: tally(prs.iter().filter_map(|p| p.author.as_deref()).filter(|a| !a.is_empty())),
        by_reviewer: tally(prs.iter().flat_map(|p| &p.reviewers).map(String::as_str)),
    }
}

/// T-shirt size of a change by its number of changed lines.
pub fn size_bucket(changed_lines: i64) -> &'static str {
    match changed_lines {
        ..=10 => "XS",
        11..=100 => "S",
        101..=500 => "M",
        501..=1000 => "L",
        _ => "XL",
    }
}

pub fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

pub fn median(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    let upper = *sorted.get(middle)?;
    Some(if sorted.len() % 2 == 1 { upper } else { f64::midpoint(sorted[middle - 1], upper) })
}

fn count<T>(items: &[T]) -> i64 {
    items.len() as i64
}

fn tally<'a>(names: impl Iterator<Item = &'a str>) -> Counts {
    let mut counts = Counts::new();
    for name in names {
        *counts.entry(name.to_owned()).or_default() += 1;
    }
    counts
}

fn stale_item(number: i64, title: &str, age_seconds: f64) -> StaleItem {
    StaleItem { number, title: title.to_owned(), age_days: round1(age_seconds / SECONDS_PER_DAY) }
}

fn oldest_first(items: impl Iterator<Item = StaleItem>) -> Vec<StaleItem> {
    let mut items: Vec<StaleItem> = items.collect();
    items.sort_by(|a, b| b.age_days.total_cmp(&a.age_days));
    items
}
