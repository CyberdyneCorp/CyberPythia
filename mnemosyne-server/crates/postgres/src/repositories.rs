use async_trait::async_trait;
use mnemosyne_core::domain::entities::Repository;
use mnemosyne_core::domain::org_scope::is_allowed;
use mnemosyne_core::ports::{PortResult, RepositoryStore};
use sqlx::postgres::PgRow;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

fn repository(row: &PgRow) -> PortResult<Repository> {
    Ok(Repository {
        id: row.col("id")?,
        connection_id: row.col("connection_id")?,
        github_id: row.col("github_id")?,
        full_name: row.col::<String>("full_name")?.try_into()?,
        description: row.col("description")?,
        visibility: row.parsed("visibility")?,
        default_branch: row.col("default_branch")?,
        primary_language: row.col("primary_language")?,
        archived: row.col("archived")?,
        github_updated_at: row.col("github_updated_at")?,
        enabled: row.col("enabled")?,
        indexing_mode: row.parsed("indexing_mode")?,
        last_synced_at: row.col("last_synced_at")?,
    })
}

fn is_visible(repository: &Repository) -> bool {
    is_allowed(repository.full_name.owner())
}

#[async_trait]
impl RepositoryStore for PgStore {
    async fn save_many(&self, repositories: &[Repository]) -> PortResult<()> {
        let mut tx = self.pool.begin().await?;
        for r in repositories {
            sqlx::query(
                "INSERT INTO repositories (id, connection_id, github_id, full_name, description,
                     visibility, default_branch, primary_language, archived, github_updated_at,
                     enabled, indexing_mode, last_synced_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
                 ON CONFLICT (github_id) DO UPDATE SET
                     connection_id = excluded.connection_id, full_name = excluded.full_name,
                     description = excluded.description, visibility = excluded.visibility,
                     default_branch = excluded.default_branch,
                     primary_language = excluded.primary_language, archived = excluded.archived,
                     github_updated_at = excluded.github_updated_at, enabled = excluded.enabled,
                     indexing_mode = excluded.indexing_mode,
                     last_synced_at = excluded.last_synced_at",
            )
            .bind(r.id)
            .bind(r.connection_id)
            .bind(r.github_id)
            .bind(r.full_name.as_str())
            .bind(&r.description)
            .bind(r.visibility.as_str())
            .bind(&r.default_branch)
            .bind(&r.primary_language)
            .bind(r.archived)
            .bind(r.github_updated_at)
            .bind(r.enabled)
            .bind(r.indexing_mode.as_str())
            .bind(r.last_synced_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<Repository>> {
        let row = sqlx::query("SELECT * FROM repositories WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(one(row, repository)?.filter(is_visible))
    }

    async fn get_by_full_name(&self, full_name: &str) -> PortResult<Option<Repository>> {
        let row = sqlx::query("SELECT * FROM repositories WHERE full_name = $1")
            .bind(full_name)
            .fetch_optional(&self.pool)
            .await?;
        Ok(one(row, repository)?.filter(is_visible))
    }

    async fn list_all(&self, enabled_only: bool) -> PortResult<Vec<Repository>> {
        let rows = sqlx::query(
            "SELECT * FROM repositories WHERE enabled OR NOT $1 ORDER BY lower(full_name)",
        )
        .bind(enabled_only)
        .fetch_all(&self.pool)
        .await?;
        let mut repositories = all(&rows, repository)?;
        repositories.retain(is_visible);
        Ok(repositories)
    }
}
