//! The job queue. A worker claims a job for a limited time and keeps renewing the claim, so
//! the jobs of a worker that stopped become available again.

use std::time::Duration;

use async_trait::async_trait;
use chrono::NaiveDate;
use mnemosyne_core::ports::{Job, JobQueue, PortResult};
use sqlx::PgPool;
use sqlx::postgres::PgQueryResult;
use sqlx::types::Json;
use uuid::Uuid;

use crate::rows::RowExt;

#[derive(Clone)]
pub struct PgJobQueue {
    pool: PgPool,
    lease: Duration,
}

/// A job this worker may run until its lease expires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedJob {
    id: Uuid,
    pub job: Job,
    /// 1 on the first run. Higher when earlier workers stopped without finishing it.
    pub attempt: i32,
}

impl PgJobQueue {
    /// `lease` is how long a job stays with a worker that does not renew it.
    pub fn new(pool: PgPool, lease: Duration) -> Self {
        Self { pool, lease }
    }

    pub fn lease(&self) -> Duration {
        self.lease
    }

    /// Take the next due job. Syncs of a repository that is being synced are left waiting.
    pub async fn claim(&self) -> PortResult<Option<ClaimedJob>> {
        let row = sqlx::query(
            "UPDATE jobs SET lease_expires_at = now() + $1, attempts = attempts + 1
             WHERE id = (
                 SELECT id FROM jobs j
                 WHERE run_at <= now()
                     AND (lease_expires_at IS NULL OR lease_expires_at < now())
                     AND NOT EXISTS (
                         SELECT FROM jobs other
                         WHERE other.repository_id = j.repository_id AND other.id <> j.id
                             AND other.lease_expires_at IS NOT NULL)
                 ORDER BY run_at, id LIMIT 1
                 FOR UPDATE SKIP LOCKED)
             RETURNING id, job, attempts",
        )
        .bind(self.lease)
        .fetch_optional(&self.pool)
        .await;
        let row = match row {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(None),
            // Another worker has just started a sync of the same repository.
            Err(sqlx::Error::Database(error)) if error.is_unique_violation() => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let Json(job) = row.col("job")?;
        Ok(Some(ClaimedJob { id: row.col("id")?, job, attempt: row.col("attempts")? }))
    }

    /// Extend the lease. Returns false when the job was lost to another worker or deleted.
    pub async fn renew(&self, claimed: &ClaimedJob) -> PortResult<bool> {
        let renewed = sqlx::query(
            "UPDATE jobs SET lease_expires_at = now() + $3 WHERE id = $1 AND attempts = $2",
        )
        .bind(claimed.id)
        .bind(claimed.attempt)
        .bind(self.lease)
        .execute(&self.pool)
        .await?;
        Ok(is_one(&renewed))
    }

    /// Remove a job that ended, successfully or not.
    pub async fn finish(&self, claimed: &ClaimedJob) -> PortResult<()> {
        sqlx::query("DELETE FROM jobs WHERE id = $1 AND attempts = $2")
            .bind(claimed.id)
            .bind(claimed.attempt)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Give a job back unfinished, for the next worker to start over.
    pub async fn release(&self, claimed: &ClaimedJob) -> PortResult<()> {
        sqlx::query("UPDATE jobs SET lease_expires_at = NULL WHERE id = $1 AND attempts = $2")
            .bind(claimed.id)
            .bind(claimed.attempt)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Whether the caller should do the daily run of `day`: true once per day.
    pub async fn claim_daily_run(&self, day: NaiveDate) -> PortResult<bool> {
        let claimed =
            sqlx::query("INSERT INTO daily_runs (day) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(day)
                .execute(&self.pool)
                .await?;
        Ok(is_one(&claimed))
    }

    /// Fail syncs that are recorded as active but no longer queued, such as those the Python
    /// release had queued in Redis. They would block every later sync of their repository.
    pub async fn fail_lost_syncs(&self) -> PortResult<u64> {
        let failed = sqlx::query(
            "UPDATE sync_jobs s SET status = 'failed', finished_at = now()
             WHERE status IN ('pending', 'running') AND NOT EXISTS (
                 SELECT FROM jobs WHERE job -> 'payload' ->> 'job_id' = s.id::text)",
        )
        .execute(&self.pool)
        .await?;
        Ok(failed.rows_affected())
    }
}

fn is_one(result: &PgQueryResult) -> bool {
    result.rows_affected() == 1
}

#[async_trait]
impl JobQueue for PgJobQueue {
    async fn enqueue(&self, job: &Job, delay_seconds: f64) -> PortResult<()> {
        let repository_id = match job {
            Job::SyncRepository { repository_id, .. } => Some(*repository_id),
            Job::DeleteConnection { .. } => None,
        };
        sqlx::query(
            "INSERT INTO jobs (id, job, repository_id, run_at)
             VALUES (gen_random_uuid(), $1, $2, now() + make_interval(secs => $3))",
        )
        .bind(Json(job))
        .bind(repository_id)
        .bind(delay_seconds)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn is_syncing(&self, repository_id: Uuid) -> PortResult<bool> {
        let syncing = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT FROM jobs WHERE repository_id = $1 AND lease_expires_at IS NOT NULL)",
        )
        .bind(repository_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(syncing)
    }
}
