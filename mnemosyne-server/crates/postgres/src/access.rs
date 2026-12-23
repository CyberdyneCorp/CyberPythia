//! Memories, API keys, the audit log and webhook deliveries.

use async_trait::async_trait;
use mnemosyne_core::domain::entities::{AgentMemory, ApiKey, AuditRecord, WebhookDelivery};
use mnemosyne_core::domain::org_scope::is_allowed;
use mnemosyne_core::domain::text::truncate_chars;
use mnemosyne_core::ports::{
    ApiKeyStore, AuditStore, MemoryFilter, MemoryStore, PortResult, WebhookDeliveryStore,
};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

const MAX_MEMORY_QUERY_CHARS: usize = 256;

fn memory(row: &PgRow) -> PortResult<AgentMemory> {
    Ok(AgentMemory {
        id: row.col("id")?,
        content: row.col("content")?,
        kind: row.col("kind")?,
        author: row.col("author")?,
        created_at: row.col("created_at")?,
        repository_id: row.col("repository_id")?,
        organization: row.col("organization")?,
    })
}

/// A pattern matching text that contains `query` literally.
fn contains_pattern(query: &str) -> String {
    let literal = truncate_chars(query, MAX_MEMORY_QUERY_CHARS)
        .replace('\\', r"\\")
        .replace('%', r"\%")
        .replace('_', r"\_");
    format!("%{literal}%")
}

impl PgStore {
    /// Memories of the given repository or organization.
    async fn list_memories(
        &self,
        repository_id: Option<Uuid>,
        organization: Option<&str>,
        filter: MemoryFilter<'_>,
    ) -> PortResult<Vec<AgentMemory>> {
        let rows = sqlx::query(
            "SELECT * FROM agent_memories
             WHERE (repository_id = $1 OR organization = $2)
                 AND ($3::text IS NULL OR kind = $3)
                 AND ($4::text IS NULL OR content ILIKE $4)
             ORDER BY created_at DESC LIMIT $5",
        )
        .bind(repository_id)
        .bind(organization)
        .bind(filter.kind)
        .bind(filter.query.map(contains_pattern))
        .bind(filter.limit)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, memory)
    }
}

#[async_trait]
impl MemoryStore for PgStore {
    async fn save(&self, m: &AgentMemory) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO agent_memories (id, repository_id, organization, kind, content, author,
                 created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO UPDATE SET
                 repository_id = excluded.repository_id, organization = excluded.organization,
                 kind = excluded.kind, content = excluded.content, author = excluded.author,
                 created_at = excluded.created_at",
        )
        .bind(m.id)
        .bind(m.repository_id)
        .bind(&m.organization)
        .bind(&m.kind)
        .bind(&m.content)
        .bind(&m.author)
        .bind(m.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<AgentMemory>> {
        let row = sqlx::query("SELECT * FROM agent_memories WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        one(row, memory)
    }

    async fn list_for_repository(
        &self,
        repository_id: Uuid,
        filter: MemoryFilter<'_>,
    ) -> PortResult<Vec<AgentMemory>> {
        self.list_memories(Some(repository_id), None, filter).await
    }

    async fn list_for_organization(
        &self,
        organization: &str,
        filter: MemoryFilter<'_>,
    ) -> PortResult<Vec<AgentMemory>> {
        if !is_allowed(organization) {
            return Ok(Vec::new());
        }
        self.list_memories(None, Some(organization), filter).await
    }

    async fn delete(&self, id: Uuid) -> PortResult<bool> {
        let deleted = sqlx::query("DELETE FROM agent_memories WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(deleted.rows_affected() > 0)
    }
}

fn api_key(row: &PgRow) -> PortResult<ApiKey> {
    Ok(ApiKey {
        id: row.col("id")?,
        label: row.col("label")?,
        prefix: row.col("prefix")?,
        key_hash: row.col("key_hash")?,
        created_by: row.col("created_by")?,
        created_at: row.col("created_at")?,
        expires_at: row.col("expires_at")?,
        revoked: row.col("revoked")?,
        allowed_organizations: row.optional_list("allowed_organizations")?,
    })
}

#[async_trait]
impl ApiKeyStore for PgStore {
    async fn save(&self, k: &ApiKey) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO api_keys (id, label, prefix, key_hash, created_by, created_at,
                 expires_at, revoked, allowed_organizations)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(k.id)
        .bind(&k.label)
        .bind(&k.prefix)
        .bind(&k.key_hash)
        .bind(&k.created_by)
        .bind(k.created_at)
        .bind(k.expires_at)
        .bind(k.revoked)
        .bind(k.allowed_organizations.as_ref().map(Json))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_by_hash(&self, key_hash: &str) -> PortResult<Option<ApiKey>> {
        let row = sqlx::query("SELECT * FROM api_keys WHERE key_hash = $1")
            .bind(key_hash)
            .fetch_optional(&self.pool)
            .await?;
        one(row, api_key)
    }

    async fn list_all(&self) -> PortResult<Vec<ApiKey>> {
        let rows = sqlx::query("SELECT * FROM api_keys ORDER BY created_at DESC")
            .fetch_all(&self.pool)
            .await?;
        all(&rows, api_key)
    }

    async fn revoke(&self, id: Uuid) -> PortResult<bool> {
        let revoked = sqlx::query("UPDATE api_keys SET revoked = true WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(revoked.rows_affected() > 0)
    }

    async fn delete(&self, id: Uuid) -> PortResult<bool> {
        let deleted =
            sqlx::query("DELETE FROM api_keys WHERE id = $1").bind(id).execute(&self.pool).await?;
        Ok(deleted.rows_affected() > 0)
    }
}

fn audit_record(row: &PgRow) -> PortResult<AuditRecord> {
    Ok(AuditRecord {
        id: row.col("id")?,
        subject: row.col("subject")?,
        client_id: row.col("client_id")?,
        operation: row.col("operation")?,
        target: row.col("target")?,
        outcome: row.col("outcome")?,
        occurred_at: row.col("occurred_at")?,
    })
}

#[async_trait]
impl AuditStore for PgStore {
    async fn record(&self, e: &AuditRecord) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO audit_log (id, subject, client_id, operation, target, outcome,
                 occurred_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(e.id)
        .bind(&e.subject)
        .bind(&e.client_id)
        .bind(&e.operation)
        .bind(&e.target)
        .bind(&e.outcome)
        .bind(e.occurred_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<AuditRecord>> {
        let rows = sqlx::query("SELECT * FROM audit_log ORDER BY occurred_at DESC LIMIT $1")
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        all(&rows, audit_record)
    }
}

fn webhook_delivery(row: &PgRow) -> PortResult<WebhookDelivery> {
    Ok(WebhookDelivery {
        id: row.col("id")?,
        delivery_id: row.col("delivery_id")?,
        event: row.col("event")?,
        action: row.col("action")?,
        repository_full_name: row.col("repository_full_name")?,
        outcome: row.col("outcome")?,
        received_at: row.col("received_at")?,
    })
}

#[async_trait]
impl WebhookDeliveryStore for PgStore {
    async fn exists(&self, delivery_id: &str) -> PortResult<bool> {
        let exists = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM webhook_deliveries WHERE delivery_id = $1)",
        )
        .bind(delivery_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }

    async fn record(&self, d: &WebhookDelivery) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO webhook_deliveries (id, delivery_id, event, action,
                 repository_full_name, outcome, received_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(d.id)
        .bind(&d.delivery_id)
        .bind(&d.event)
        .bind(&d.action)
        .bind(&d.repository_full_name)
        .bind(&d.outcome)
        .bind(d.received_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<WebhookDelivery>> {
        let rows =
            sqlx::query("SELECT * FROM webhook_deliveries ORDER BY received_at DESC LIMIT $1")
                .bind(limit)
                .fetch_all(&self.pool)
                .await?;
        all(&rows, webhook_delivery)
    }
}
