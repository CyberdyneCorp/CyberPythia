//! Current metrics, and the daily snapshots behind the trends.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{Days, NaiveDate, Utc};
use mnemosyne_core::domain::entities::{MetricsSnapshot, ReadinessSnapshot};
use mnemosyne_core::ports::{
    MetricsHistoryStore, MetricsStore, PortResult, ReadinessHistoryStore, StoredMetrics,
};
use sqlx::postgres::PgRow;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

fn stored_metrics(row: &PgRow) -> PortResult<StoredMetrics> {
    Ok(StoredMetrics {
        issue_metrics: row.col("issue_metrics")?,
        pr_metrics: row.col("pr_metrics")?,
        summary: row.col("summary")?,
        computed_at: row.col("computed_at")?,
    })
}

#[async_trait]
impl MetricsStore for PgStore {
    async fn save(&self, repository_id: Uuid, m: &StoredMetrics) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO repository_metrics (repository_id, issue_metrics, pr_metrics, summary,
                 computed_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (repository_id) DO UPDATE SET
                 issue_metrics = excluded.issue_metrics, pr_metrics = excluded.pr_metrics,
                 summary = excluded.summary, computed_at = excluded.computed_at",
        )
        .bind(repository_id)
        .bind(&m.issue_metrics)
        .bind(&m.pr_metrics)
        .bind(&m.summary)
        .bind(m.computed_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get(&self, repository_id: Uuid) -> PortResult<Option<StoredMetrics>> {
        let row = sqlx::query("SELECT * FROM repository_metrics WHERE repository_id = $1")
            .bind(repository_id)
            .fetch_optional(&self.pool)
            .await?;
        one(row, stored_metrics)
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, StoredMetrics>> {
        let rows = sqlx::query("SELECT * FROM repository_metrics").fetch_all(&self.pool).await?;
        rows.iter().map(|row| Ok((row.col("repository_id")?, stored_metrics(row)?))).collect()
    }
}

/// The first day to keep, or `None` to keep everything.
fn first_kept_day(retention_days: i64) -> Option<NaiveDate> {
    let days = u64::try_from(retention_days).ok().filter(|days| *days > 0)?;
    Utc::now().date_naive().checked_sub_days(Days::new(days))
}

fn group<T>(snapshots: Vec<T>, repository_id: fn(&T) -> Uuid) -> HashMap<Uuid, Vec<T>> {
    let mut groups: HashMap<_, Vec<_>> = HashMap::new();
    for snapshot in snapshots {
        groups.entry(repository_id(&snapshot)).or_default().push(snapshot);
    }
    groups
}

fn metrics_snapshot(row: &PgRow) -> PortResult<MetricsSnapshot> {
    Ok(MetricsSnapshot {
        repository_id: row.col("repository_id")?,
        captured_on: row.col("captured_on")?,
        captured_at: row.col("captured_at")?,
        open_issues: row.int("open_issues")?,
        closed_issues: row.int("closed_issues")?,
        open_prs: row.int("open_prs")?,
        merged_prs: row.int("merged_prs")?,
        median_cycle_seconds: row.col("median_cycle_seconds")?,
        health_overall: row.col("health_overall")?,
    })
}

#[async_trait]
impl MetricsHistoryStore for PgStore {
    async fn record(&self, s: &MetricsSnapshot) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO repository_metrics_snapshots (id, repository_id, captured_on,
                 captured_at, open_issues, closed_issues, open_prs, merged_prs,
                 median_cycle_seconds, health_overall)
             VALUES (gen_random_uuid(), $1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (repository_id, captured_on) DO UPDATE SET
                 captured_at = excluded.captured_at, open_issues = excluded.open_issues,
                 closed_issues = excluded.closed_issues, open_prs = excluded.open_prs,
                 merged_prs = excluded.merged_prs,
                 median_cycle_seconds = excluded.median_cycle_seconds,
                 health_overall = excluded.health_overall",
        )
        .bind(s.repository_id)
        .bind(s.captured_on)
        .bind(s.captured_at)
        .bind(s.open_issues)
        .bind(s.closed_issues)
        .bind(s.open_prs)
        .bind(s.merged_prs)
        .bind(s.median_cycle_seconds)
        .bind(s.health_overall)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<MetricsSnapshot>> {
        let rows = sqlx::query(
            "SELECT * FROM repository_metrics_snapshots WHERE repository_id = $1
             ORDER BY captured_on",
        )
        .bind(repository_id)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, metrics_snapshot)
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<MetricsSnapshot>>> {
        let rows = sqlx::query("SELECT * FROM repository_metrics_snapshots ORDER BY captured_on")
            .fetch_all(&self.pool)
            .await?;
        Ok(group(all(&rows, metrics_snapshot)?, |s| s.repository_id))
    }

    async fn prune(&self, retention_days: i64) -> PortResult<u64> {
        let Some(day) = first_kept_day(retention_days) else { return Ok(0) };
        let deleted =
            sqlx::query("DELETE FROM repository_metrics_snapshots WHERE captured_on < $1")
                .bind(day)
                .execute(&self.pool)
                .await?;
        Ok(deleted.rows_affected())
    }
}

fn readiness_snapshot(row: &PgRow) -> PortResult<ReadinessSnapshot> {
    Ok(ReadinessSnapshot {
        repository_id: row.col("repository_id")?,
        captured_on: row.col("captured_on")?,
        captured_at: row.col("captured_at")?,
        gate: row.col("gate")?,
    })
}

#[async_trait]
impl ReadinessHistoryStore for PgStore {
    async fn record(&self, s: &ReadinessSnapshot) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO repository_readiness_snapshots (id, repository_id, captured_on,
                 captured_at, gate)
             VALUES (gen_random_uuid(), $1, $2, $3, $4)
             ON CONFLICT (repository_id, captured_on) DO UPDATE SET
                 captured_at = excluded.captured_at, gate = excluded.gate",
        )
        .bind(s.repository_id)
        .bind(s.captured_on)
        .bind(s.captured_at)
        .bind(&s.gate)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<ReadinessSnapshot>> {
        let rows = sqlx::query(
            "SELECT * FROM repository_readiness_snapshots WHERE repository_id = $1
             ORDER BY captured_on",
        )
        .bind(repository_id)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, readiness_snapshot)
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<ReadinessSnapshot>>> {
        let rows = sqlx::query("SELECT * FROM repository_readiness_snapshots ORDER BY captured_on")
            .fetch_all(&self.pool)
            .await?;
        Ok(group(all(&rows, readiness_snapshot)?, |s| s.repository_id))
    }

    async fn prune(&self, retention_days: i64) -> PortResult<u64> {
        let Some(day) = first_kept_day(retention_days) else { return Ok(0) };
        let deleted =
            sqlx::query("DELETE FROM repository_readiness_snapshots WHERE captured_on < $1")
                .bind(day)
                .execute(&self.pool)
                .await?;
        Ok(deleted.rows_affected())
    }
}
