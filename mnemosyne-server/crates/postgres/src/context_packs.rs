use async_trait::async_trait;
use mnemosyne_core::domain::entities::{ContextPack, Timestamp, iso_format};
use mnemosyne_core::domain::enums::IndexingMode;
use mnemosyne_core::domain::text::{sha256_hex, strip};
use mnemosyne_core::ports::{ContextPackStore, PortResult};
use sqlx::types::Json;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::RowExt;

/// Questions that differ only in case or surrounding space share a pack.
fn query_hash(query: &str) -> String {
    sha256_hex(strip(query).to_lowercase().as_bytes())
}

/// The column holds text in the format of the Python release.
fn sync_key(at: Option<Timestamp>) -> String {
    at.map(iso_format).unwrap_or_default()
}

#[async_trait]
impl ContextPackStore for PgStore {
    async fn save(&self, p: &ContextPack) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO context_packs (id, repository_id, query, query_hash, mode, payload,
                 sync_timestamp, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(p.id)
        .bind(p.repository_id)
        .bind(&p.query)
        .bind(query_hash(&p.query))
        .bind(p.mode.as_str())
        .bind(Json(&p.content))
        .bind(sync_key(p.sync_timestamp))
        .bind(p.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn find_cached(
        &self,
        repository_id: Uuid,
        query: &str,
        mode: IndexingMode,
        sync_timestamp: Option<Timestamp>,
    ) -> PortResult<Option<ContextPack>> {
        let row = sqlx::query(
            "SELECT id, query, payload, created_at FROM context_packs
             WHERE repository_id = $1 AND query_hash = $2 AND mode = $3 AND sync_timestamp = $4
             ORDER BY created_at DESC NULLS LAST LIMIT 1",
        )
        .bind(repository_id)
        .bind(query_hash(query))
        .bind(mode.as_str())
        .bind(sync_key(sync_timestamp))
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let Json(content) = row.col("payload")?;
        Ok(Some(ContextPack {
            id: row.col("id")?,
            repository_id,
            query: row.col("query")?,
            mode,
            content,
            sync_timestamp,
            created_at: row.col("created_at")?,
        }))
    }
}
