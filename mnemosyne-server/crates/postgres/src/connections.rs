use async_trait::async_trait;
use mnemosyne_core::domain::entities::GitHubConnection;
use mnemosyne_core::ports::{ConnectionStore, PortResult};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

fn connection(row: &PgRow) -> PortResult<GitHubConnection> {
    Ok(GitHubConnection {
        id: row.col("id")?,
        owner: row.col("owner")?,
        owner_type: row.col("owner_type")?,
        kind: row.parsed("kind")?,
        encrypted_token: row.col("encrypted_token")?,
        token_hint: row.col("token_hint")?,
        app_id: row.col("app_id")?,
        installation_id: row.col("installation_id")?,
        encrypted_private_key: row.col("encrypted_private_key")?,
        encrypted_webhook_secret: row.col("encrypted_webhook_secret")?,
        permissions: row.list("permissions")?,
        status: row.parsed("status")?,
        created_at: row.col("created_at")?,
        updated_at: row.col("updated_at")?,
    })
}

#[async_trait]
impl ConnectionStore for PgStore {
    async fn save(&self, c: &GitHubConnection) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO github_connections (id, owner, owner_type, kind, encrypted_token,
                 token_hint, app_id, installation_id, encrypted_private_key,
                 encrypted_webhook_secret, permissions, status, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
             ON CONFLICT (id) DO UPDATE SET
                 owner = excluded.owner, owner_type = excluded.owner_type, kind = excluded.kind,
                 encrypted_token = excluded.encrypted_token, token_hint = excluded.token_hint,
                 app_id = excluded.app_id, installation_id = excluded.installation_id,
                 encrypted_private_key = excluded.encrypted_private_key,
                 encrypted_webhook_secret = excluded.encrypted_webhook_secret,
                 permissions = excluded.permissions, status = excluded.status,
                 created_at = excluded.created_at, updated_at = excluded.updated_at",
        )
        .bind(c.id)
        .bind(&c.owner)
        .bind(&c.owner_type)
        .bind(c.kind.as_str())
        .bind(&c.encrypted_token)
        .bind(&c.token_hint)
        .bind(&c.app_id)
        .bind(&c.installation_id)
        .bind(&c.encrypted_private_key)
        .bind(&c.encrypted_webhook_secret)
        .bind(Json(&c.permissions))
        .bind(c.status.as_str())
        .bind(c.created_at)
        .bind(c.updated_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<GitHubConnection>> {
        let row = sqlx::query("SELECT * FROM github_connections WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        one(row, connection)
    }

    async fn get_by_owner(&self, owner: &str) -> PortResult<Option<GitHubConnection>> {
        let row = sqlx::query("SELECT * FROM github_connections WHERE owner = $1")
            .bind(owner)
            .fetch_optional(&self.pool)
            .await?;
        one(row, connection)
    }

    async fn list_all(&self) -> PortResult<Vec<GitHubConnection>> {
        let rows = sqlx::query("SELECT * FROM github_connections ORDER BY owner")
            .fetch_all(&self.pool)
            .await?;
        all(&rows, connection)
    }

    async fn delete(&self, id: Uuid) -> PortResult<()> {
        sqlx::query("DELETE FROM github_connections WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
