//! Delivery statistics and engineering-intelligence thresholds.

use chrono::Duration;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::entities::Timestamp;
use super::metrics::Counts;

const SECONDS_PER_DAY: f64 = 86_400.0;
const ABANDONED_AFTER_DAYS: i64 = 180;
const ACTIVE_WITHIN_DAYS: i64 = 30;
const MIN_FORECAST_POINTS: usize = 2;
pub const STALE_SYNC_AFTER_DAYS: i64 = 14;
pub const HIGH_BACKLOG_OPEN_ISSUES: i64 = 40;

pub const WORK_CLASSES: [&str; 5] = ["feature", "bug", "tech_debt", "docs", "other"];
const LABEL_CLASSES: [(&str, &str); 11] = [
    ("bug", "bug"),
    ("defect", "bug"),
    ("regression", "bug"),
    ("feature", "feature"),
    ("enhancement", "feature"),
    ("tech-debt", "tech_debt"),
    ("tech debt", "tech_debt"),
    ("refactor", "tech_debt"),
    ("chore", "tech_debt"),
    ("docs", "docs"),
    ("documentation", "docs"),
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Percentiles {
    pub n: usize,
    pub p50: Option<f64>,
    pub p85: Option<f64>,
    pub p95: Option<f64>,
}

pub fn percentiles(values: &[f64]) -> Percentiles {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |q| percentile(&sorted, q);
    Percentiles { n: sorted.len(), p50: at(50.0), p85: at(85.0), p95: at(95.0) }
}

/// Linear interpolation between the closest ranks of a sorted slice.
fn percentile(sorted: &[f64], q: f64) -> Option<f64> {
    let last = sorted.len().checked_sub(1)?;
    let rank = q / 100.0 * last as f64;
    let low = rank as usize;
    let high = (low + 1).min(last);
    Some(sorted[low] + (sorted[high] - sorted[low]) * (rank - low as f64))
}

/// Open items by age in days.
pub fn aging_buckets(ages_seconds: &[f64]) -> Counts {
    let mut buckets: Counts =
        ["0-7", "7-30", "30-90", "90+"].into_iter().map(|b| (b.to_owned(), 0)).collect();
    for age in ages_seconds {
        let days = age / SECONDS_PER_DAY;
        let bucket = [7.0, 30.0, 90.0].iter().take_while(|limit| days >= **limit).count();
        buckets[bucket] += 1;
    }
    buckets
}

/// The work class of an item: the first label with a known keyword wins.
pub fn classify_labels(labels: &[String]) -> &'static str {
    labels
        .iter()
        .map(|label| label.to_lowercase())
        .find_map(|label| LABEL_CLASSES.iter().find(|(key, _)| label.contains(key)))
        .map_or("other", |(_, class)| class)
}

pub fn work_mix<'a>(label_sets: impl IntoIterator<Item = &'a Vec<String>>) -> Counts {
    let mut mix: Counts = WORK_CLASSES.iter().map(|class| ((*class).to_owned(), 0)).collect();
    for labels in label_sets {
        *mix.entry(classify_labels(labels).to_owned()).or_default() += 1;
    }
    mix
}

/// The fewest authors who cover at least half of all contributions.
pub fn bus_factor(by_author: &Counts) -> Option<usize> {
    let total: i64 = by_author.values().sum();
    if total <= 0 {
        return None;
    }
    let mut counts: Vec<i64> = by_author.values().copied().collect();
    counts.sort_unstable_by(|a, b| b.cmp(a));
    let mut covered = 0;
    counts
        .iter()
        .position(|count| {
            covered += count;
            covered * 2 >= total
        })
        .map(|index| index + 1)
}

/// Share of all reviews done by the busiest reviewer.
pub fn review_concentration(by_reviewer: &Counts) -> Option<f64> {
    let total: i64 = by_reviewer.values().sum();
    let most = by_reviewer.values().max()?;
    (total > 0).then(|| *most as f64 / total as f64)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    pub projected_days: Option<f64>,
    pub close_rate_per_day: Option<f64>,
    pub reason: Option<String>,
}

/// Days to clear the backlog at the recent close rate, or the reason there is no projection.
pub fn backlog_forecast(open_count: i64, closed_deltas: &[i64]) -> Forecast {
    let without = |rate, reason: &str| Forecast {
        projected_days: None,
        close_rate_per_day: rate,
        reason: Some(reason.to_owned()),
    };
    if closed_deltas.len() < MIN_FORECAST_POINTS {
        return without(None, "insufficient history");
    }
    let rate = closed_deltas.iter().sum::<i64>() as f64 / closed_deltas.len() as f64;
    if rate <= 0.0 {
        return without(Some(0.0), "backlog not shrinking");
    }
    Forecast {
        projected_days: Some(open_count as f64 / rate),
        close_rate_per_day: Some(rate),
        reason: None,
    }
}

pub fn is_abandoned(last_activity: Option<Timestamp>, now: Timestamp) -> bool {
    last_activity.is_some_and(|at| now - at >= Duration::days(ABANDONED_AFTER_DAYS))
}

pub fn is_active(last_activity: Option<Timestamp>, now: Timestamp) -> bool {
    last_activity.is_some_and(|at| now - at <= Duration::days(ACTIVE_WITHIN_DAYS))
}

pub fn bug_label_count(by_label: &IndexMap<String, i64>) -> i64 {
    by_label
        .iter()
        .filter(|(label, _)| {
            matches!(label.to_lowercase().as_str(), "bug" | "defect" | "regression")
        })
        .map(|(_, count)| count)
        .sum()
}

pub fn risk_level(reason_count: usize) -> &'static str {
    match reason_count {
        0 => "low",
        1 | 2 => "medium",
        _ => "high",
    }
}
