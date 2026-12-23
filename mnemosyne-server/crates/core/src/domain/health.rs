//! Repository health score: a weighted mean of the components whose inputs are known.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::entities::{Timestamp, iso_format, seconds_between};
use super::metrics::mean;
use super::signals::RepositorySignals;
use super::text::round1;

const SECONDS_PER_DAY: f64 = 86_400.0;
const MANY_STALE_ITEMS: i64 = 5;
const LOW_ACTIVITY_SCORE: f64 = 40.0;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HealthInputs {
    pub synced: bool,
    pub has_readme: bool,
    pub has_docs: bool,
    pub has_openspec: bool,
    pub merged_prs: i64,
    pub median_merge_seconds: Option<f64>,
    pub merge_rate: Option<f64>,
    pub median_issue_resolution_seconds: Option<f64>,
    pub open_issues: i64,
    pub stale_issue_count: i64,
    pub open_prs: i64,
    pub stale_pr_count: i64,
    pub last_activity: Option<Timestamp>,
    pub signals: RepositorySignals,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ComponentScore {
    pub name: &'static str,
    pub weight: f64,
    /// 0 to 100, or `None` when the inputs are unknown.
    pub score: Option<f64>,
    pub inputs: Map<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthFinding {
    pub severity: Severity,
    pub message: String,
    pub metric: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RepositoryHealth {
    pub components: Vec<ComponentScore>,
    pub overall: Option<f64>,
    pub grade: Option<&'static str>,
    pub findings: Vec<HealthFinding>,
    pub has_data: bool,
}

pub fn score(inputs: &HealthInputs, now: Timestamp) -> RepositoryHealth {
    if !inputs.synced {
        return RepositoryHealth {
            components: Vec::new(),
            overall: None,
            grade: None,
            findings: Vec::new(),
            has_data: false,
        };
    }
    let activity = activity(inputs, now);
    let findings = findings(inputs, activity.score);
    let components = vec![
        documentation(inputs),
        delivery(inputs),
        maintenance(inputs),
        testing_ci(inputs),
        activity,
    ];
    let overall = weighted_mean(&components);
    RepositoryHealth {
        overall: overall.map(round1),
        grade: overall.map(grade),
        components,
        findings,
        has_data: true,
    }
}

fn weighted_mean(components: &[ComponentScore]) -> Option<f64> {
    let present = || components.iter().filter_map(|c| Some((c.score?, c.weight)));
    let weight: f64 = present().map(|(_, weight)| weight).sum();
    (weight > 0.0).then(|| present().map(|(score, weight)| score * weight).sum::<f64>() / weight)
}

pub fn grade(overall: f64) -> &'static str {
    match overall {
        s if s >= 90.0 => "A",
        s if s >= 75.0 => "B",
        s if s >= 60.0 => "C",
        s if s >= 40.0 => "D",
        _ => "F",
    }
}

/// 100 up to `best_days`, 0 from `worst_days`, linear between.
fn decay(seconds: Option<f64>, best_days: f64, worst_days: f64) -> Option<f64> {
    let days = seconds? / SECONDS_PER_DAY;
    Some((100.0 * (worst_days - days) / (worst_days - best_days)).clamp(0.0, 100.0))
}

fn component(
    name: &'static str,
    weight: f64,
    score: Option<f64>,
    inputs: impl IntoIterator<Item = (&'static str, Value)>,
) -> ComponentScore {
    let inputs = inputs.into_iter().map(|(key, value)| (key.to_owned(), value)).collect();
    ComponentScore { name, weight, score, inputs }
}

fn documentation(inputs: &HealthInputs) -> ComponentScore {
    let points = |present: bool, value: f64| if present { value } else { 0.0 };
    let score = points(inputs.has_readme, 40.0)
        + points(inputs.has_docs, 30.0)
        + points(inputs.has_openspec, 30.0);
    component(
        "documentation",
        0.25,
        Some(score),
        [
            ("has_readme", json!(inputs.has_readme)),
            ("has_docs", json!(inputs.has_docs)),
            ("has_openspec", json!(inputs.has_openspec)),
        ],
    )
}

fn delivery(inputs: &HealthInputs) -> ComponentScore {
    let parts: Vec<f64> = [
        inputs.merge_rate.map(|rate| (rate * 100.0).clamp(0.0, 100.0)),
        decay(inputs.median_merge_seconds, 1.0, 21.0),
        decay(inputs.median_issue_resolution_seconds, 2.0, 30.0),
    ]
    .into_iter()
    .flatten()
    .collect();
    component(
        "delivery",
        0.25,
        mean(&parts),
        [
            ("merge_rate", json!(inputs.merge_rate)),
            ("median_merge_seconds", json!(inputs.median_merge_seconds)),
            ("median_issue_resolution_seconds", json!(inputs.median_issue_resolution_seconds)),
        ],
    )
}

fn maintenance(inputs: &HealthInputs) -> ComponentScore {
    let open = inputs.open_issues + inputs.open_prs;
    let stale = stale_items(inputs);
    let score = (open != 0).then(|| (100.0 * (1.0 - stale as f64 / open as f64)).clamp(0.0, 100.0));
    component("maintenance", 0.20, score, [("open", json!(open)), ("stale", json!(stale))])
}

fn testing_ci(inputs: &HealthInputs) -> ComponentScore {
    let known: Vec<f64> = [inputs.signals.has_tests, inputs.signals.has_ci]
        .into_iter()
        .flatten()
        .map(|present| if present { 100.0 } else { 0.0 })
        .collect();
    component(
        "testing_ci",
        0.15,
        mean(&known),
        [("has_tests", json!(inputs.signals.has_tests)), ("has_ci", json!(inputs.signals.has_ci))],
    )
}

fn activity(inputs: &HealthInputs, now: Timestamp) -> ComponentScore {
    let age = inputs.last_activity.map(|at| seconds_between(at, now));
    component(
        "activity",
        0.15,
        decay(age, 7.0, 180.0),
        [("last_activity", json!(inputs.last_activity.map(iso_format)))],
    )
}

fn stale_items(inputs: &HealthInputs) -> i64 {
    inputs.stale_issue_count + inputs.stale_pr_count
}

/// Reasons for lost points, most severe first.
fn findings(inputs: &HealthInputs, activity_score: Option<f64>) -> Vec<HealthFinding> {
    use Severity::{Info, Warning};
    let stale = stale_items(inputs);
    let stale_severity = if stale >= MANY_STALE_ITEMS { Warning } else { Info };
    let is_quiet = activity_score.is_some_and(|score| score < LOW_ACTIVITY_SCORE);
    let checks = [
        (!inputs.has_readme, Warning, "No README captured".to_owned(), "has_readme"),
        (!inputs.has_docs, Info, "No documentation captured".to_owned(), "has_docs"),
        (inputs.signals.has_ci == Some(false), Warning, "No CI configured".to_owned(), "has_ci"),
        (
            inputs.signals.has_tests == Some(false),
            Warning,
            "No tests detected".to_owned(),
            "has_tests",
        ),
        (
            stale != 0,
            stale_severity,
            format!("{stale} stale open item(s) past the stale threshold"),
            "stale",
        ),
        (is_quiet, Warning, "No recent activity".to_owned(), "activity"),
    ];
    let mut findings: Vec<HealthFinding> = checks
        .into_iter()
        .filter(|(applies, ..)| *applies)
        .map(|(_, severity, message, metric)| HealthFinding { severity, message, metric })
        .collect();
    findings.sort_by_key(|finding| finding.severity);
    findings
}
