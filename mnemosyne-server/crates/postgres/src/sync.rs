//! Sync jobs, scheduled runs and organizations.

use async_trait::async_trait;
use mnemosyne_core::domain::entities::{Organization, SyncJob, SyncRun, SyncStepResult};
use mnemosyne_core::ports::{OrganizationStore, PortResult, SyncJobStore, SyncRunStore};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

fn sync_job(row: &PgRow) -> PortResult<SyncJob> {
    let Json(steps): Json<Vec<SyncStepResult>> = row.col("steps")?;
    Ok(SyncJob {
        id: row.col("id")?,
        repository_id: row.col("repository_id")?,
        mode: row.parsed("mode")?,
        status: row.parsed("status")?,
        steps,
        started_at: row.col("started_at")?,
        finished_at: row.col("finished_at")?,
        triggered_by: row.col("triggered_by")?,
    })
}

#[async_trait]
impl SyncJobStore for PgStore {
    async fn save(&self, j: &SyncJob) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO sync_jobs (id, repository_id, mode, status, steps, started_at,
                 finished_at, triggered_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (id) DO UPDATE SET
                 mode = excluded.mode, status = excluded.status, steps = excluded.steps,
                 started_at = excluded.started_at, finished_at = excluded.finished_at,
                 triggered_by = excluded.triggered_by",
        )
        .bind(j.id)
        .bind(j.repository_id)
        .bind(j.mode.as_str())
        .bind(j.status.as_str())
        .bind(Json(&j.steps))
        .bind(j.started_at)
        .bind(j.finished_at)
        .bind(&j.triggered_by)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<SyncJob>> {
        let row = sqlx::query("SELECT * FROM sync_jobs WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        one(row, sync_job)
    }

    async fn get_latest(&self, repository_id: Uuid) -> PortResult<Option<SyncJob>> {
        let row = sqlx::query(
            "SELECT * FROM sync_jobs WHERE repository_id = $1
             ORDER BY started_at DESC NULLS LAST LIMIT 1",
        )
        .bind(repository_id)
        .fetch_optional(&self.pool)
        .await?;
        one(row, sync_job)
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<SyncJob>> {
        let rows =
            sqlx::query("SELECT * FROM sync_jobs ORDER BY started_at DESC NULLS LAST LIMIT $1")
                .bind(limit)
                .fetch_all(&self.pool)
                .await?;
        all(&rows, sync_job)
    }
}

fn sync_run(row: &PgRow) -> PortResult<SyncRun> {
    Ok(SyncRun {
        id: row.col("id")?,
        trigger: row.col("trigger")?,
        started_at: row.col("started_at")?,
        finished_at: row.col("finished_at")?,
        discovered: row.int("discovered")?,
        newly_enabled: row.int("newly_enabled")?,
        skipped_archived: row.int("skipped_archived")?,
        enqueued: row.int("enqueued")?,
        skipped: row.int("skipped")?,
        failed: row.int("failed")?,
    })
}

#[async_trait]
impl SyncRunStore for PgStore {
    async fn record(&self, r: &SyncRun) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO sync_run_history (id, trigger, started_at, finished_at, discovered,
                 newly_enabled, skipped_archived, enqueued, skipped, failed)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(r.id)
        .bind(&r.trigger)
        .bind(r.started_at)
        .bind(r.finished_at)
        .bind(r.discovered)
        .bind(r.newly_enabled)
        .bind(r.skipped_archived)
        .bind(r.enqueued)
        .bind(r.skipped)
        .bind(r.failed)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<SyncRun>> {
        let rows = sqlx::query("SELECT * FROM sync_run_history ORDER BY finished_at DESC LIMIT $1")
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        all(&rows, sync_run)
    }
}

fn organization(row: &PgRow) -> PortResult<Organization> {
    Ok(Organization { login: row.col("login")?, sync_enabled: row.col("sync_enabled")? })
}

#[async_trait]
impl OrganizationStore for PgStore {
    async fn add_missing(&self, logins: &[String], sync_enabled: bool) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO organizations (id, login, sync_enabled)
             SELECT gen_random_uuid(), login, $2 FROM unnest($1::text[]) AS login
             ON CONFLICT (login) DO NOTHING",
        )
        .bind(logins)
        .bind(sync_enabled)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_all(&self) -> PortResult<Vec<Organization>> {
        let rows = sqlx::query("SELECT * FROM organizations ORDER BY lower(login)")
            .fetch_all(&self.pool)
            .await?;
        all(&rows, organization)
    }

    async fn set_enabled(&self, login: &str, enabled: bool) -> PortResult<Option<Organization>> {
        let row =
            sqlx::query("UPDATE organizations SET sync_enabled = $2 WHERE login = $1 RETURNING *")
                .bind(login)
                .bind(enabled)
                .fetch_optional(&self.pool)
                .await?;
        one(row, organization)
    }
}
