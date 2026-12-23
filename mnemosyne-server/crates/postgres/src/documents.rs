use std::collections::HashSet;

use async_trait::async_trait;
use mnemosyne_core::domain::entities::{Document, OpenSpecChange};
use mnemosyne_core::ports::{DocumentStore, OpenSpecStore, PortResult};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

fn document(row: &PgRow) -> PortResult<Document> {
    Ok(Document {
        id: row.col("id")?,
        repository_id: row.col("repository_id")?,
        path: row.col("path")?,
        kind: row.parsed("type")?,
        title: row.col("title")?,
        content: row.col("content")?,
        content_hash: row.col("content_hash")?,
        last_commit_sha: row.col("last_commit_sha")?,
        quarantined: row.col("quarantined")?,
        embedding_status: row.parsed("embedding_status")?,
        captured_at: row.col("captured_at")?,
    })
}

#[async_trait]
impl DocumentStore for PgStore {
    async fn save(&self, d: &Document) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO documents (id, repository_id, path, type, title, content, content_hash,
                 last_commit_sha, quarantined, embedding_status, captured_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (repository_id, path) DO UPDATE SET
                 type = excluded.type, title = excluded.title, content = excluded.content,
                 content_hash = excluded.content_hash, last_commit_sha = excluded.last_commit_sha,
                 quarantined = excluded.quarantined,
                 embedding_status = excluded.embedding_status, captured_at = excluded.captured_at",
        )
        .bind(d.id)
        .bind(d.repository_id)
        .bind(&d.path)
        .bind(d.kind.as_str())
        .bind(&d.title)
        .bind(&d.content)
        .bind(&d.content_hash)
        .bind(&d.last_commit_sha)
        .bind(d.quarantined)
        .bind(d.embedding_status.as_str())
        .bind(d.captured_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<Document>> {
        let row = sqlx::query("SELECT * FROM documents WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        one(row, document)
    }

    async fn get_by_path(&self, repository_id: Uuid, path: &str) -> PortResult<Option<Document>> {
        let row = sqlx::query("SELECT * FROM documents WHERE repository_id = $1 AND path = $2")
            .bind(repository_id)
            .bind(path)
            .fetch_optional(&self.pool)
            .await?;
        one(row, document)
    }

    async fn list_without_content(&self, repository_id: Uuid) -> PortResult<Vec<Document>> {
        let rows = sqlx::query(
            "SELECT id, repository_id, path, type, title, NULL::text AS content, content_hash,
                 last_commit_sha, quarantined, embedding_status, captured_at
             FROM documents WHERE repository_id = $1 ORDER BY path",
        )
        .bind(repository_id)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, document)
    }

    async fn delete_missing(
        &self,
        repository_id: Uuid,
        seen_paths: &HashSet<String>,
    ) -> PortResult<u64> {
        let seen: Vec<&str> = seen_paths.iter().map(String::as_str).collect();
        let deleted =
            sqlx::query("DELETE FROM documents WHERE repository_id = $1 AND path <> ALL ($2)")
                .bind(repository_id)
                .bind(seen)
                .execute(&self.pool)
                .await?;
        Ok(deleted.rows_affected())
    }
}

fn openspec_change(row: &PgRow) -> PortResult<OpenSpecChange> {
    Ok(OpenSpecChange {
        id: row.col("id")?,
        repository_id: row.col("repository_id")?,
        change_id: row.col("change_id")?,
        path: row.col("path")?,
        status: row.parsed("status")?,
        proposal: row.col("proposal")?,
        design: row.col("design")?,
        tasks: row.col("tasks")?,
        affected_specs: row.list("affected_specs")?,
        content_hash: row.col("content_hash")?,
    })
}

#[async_trait]
impl OpenSpecStore for PgStore {
    async fn save(&self, c: &OpenSpecChange) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO openspec_changes (id, repository_id, change_id, path, status, proposal,
                 design, tasks, affected_specs, content_hash)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             ON CONFLICT (repository_id, change_id) DO UPDATE SET
                 path = excluded.path, status = excluded.status, proposal = excluded.proposal,
                 design = excluded.design, tasks = excluded.tasks,
                 affected_specs = excluded.affected_specs, content_hash = excluded.content_hash",
        )
        .bind(c.id)
        .bind(c.repository_id)
        .bind(&c.change_id)
        .bind(&c.path)
        .bind(c.status.as_str())
        .bind(&c.proposal)
        .bind(&c.design)
        .bind(&c.tasks)
        .bind(Json(&c.affected_specs))
        .bind(&c.content_hash)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<OpenSpecChange>> {
        let rows = sqlx::query(
            "SELECT * FROM openspec_changes WHERE repository_id = $1 ORDER BY change_id",
        )
        .bind(repository_id)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, openspec_change)
    }
}
