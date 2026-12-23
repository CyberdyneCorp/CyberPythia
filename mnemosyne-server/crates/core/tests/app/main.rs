//! Use cases against in-memory ports.
#![allow(clippy::unwrap_used)] // A failed unwrap is a failed test.

mod access;
mod code;
mod connections;
mod context;
mod delivery;
mod incremental_sync;
mod intelligence;
mod memory;
mod readiness;
mod repositories;
mod scheduled;
mod sync;
mod webhooks;

use mnemosyne_core::domain::entities::{MetricsSnapshot, Repository, now};
use mnemosyne_core::ports::StoredMetrics;
use mnemosyne_core::testing::TestApp;
use serde_json::{Value, json};
use uuid::Uuid;

/// Store a repository and return it.
fn add(t: &TestApp, repository: Repository) -> Repository {
    t.store.tables().repositories.push(repository.clone());
    repository
}

fn set_metrics(t: &TestApp, id: Uuid, issues: Value, prs: Value, summary: Value) {
    let metrics =
        StoredMetrics { issue_metrics: issues, pr_metrics: prs, summary, computed_at: now() };
    t.store.tables().metrics.insert(id, metrics);
}

/// Snapshots of consecutive days, given as (closed issues, open issues).
fn add_history(t: &TestApp, repository_id: Uuid, days: &[(i64, i64)]) {
    for (day, (closed_issues, open_issues)) in (1..).zip(days) {
        t.store.tables().metrics_history.push(MetricsSnapshot {
            repository_id,
            captured_on: chrono::NaiveDate::from_ymd_opt(2026, 7, day).unwrap(),
            captured_at: now(),
            open_issues: *open_issues,
            closed_issues: *closed_issues,
            open_prs: 0,
            merged_prs: 0,
            median_cycle_seconds: None,
            health_overall: Some(80.0),
        });
    }
}

/// The `key` of every item of a JSON array.
fn pluck(items: &Value, key: &str) -> Value {
    json!(items.as_array().unwrap().iter().map(|item| &item[key]).collect::<Vec<_>>())
}

/// Assert that a result is the given `AppError` variant.
macro_rules! assert_refused {
    ($result:expr, $error:ident) => {
        let result = $result;
        assert!(
            matches!(result, Err(mnemosyne_core::AppError::$error(..))),
            "expected {}, got {:?}",
            stringify!($error),
            result.map(|_| "success")
        );
    };
}
pub(crate) use assert_refused;
