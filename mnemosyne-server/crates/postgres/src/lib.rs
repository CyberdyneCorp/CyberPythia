//! PostgreSQL adapter: schema, stores, vector search and the job queue.

mod access;
mod connections;
mod context_packs;
mod documents;
mod embeddings;
mod files;
mod history;
mod oauth;
mod queue;
mod repositories;
mod rows;
mod schema;
mod sync;
mod work_items;

use std::time::Duration;

use sqlx::postgres::{PgPool, PgPoolOptions};

pub use embeddings::PgEmbeddingStore;
pub use oauth::{Grant, NewToken, OAuthClient, PgOAuthStore, SignIn, SignInKey, TokenKind};
pub use queue::{ClaimedJob, PgJobQueue};
pub use schema::{MIGRATOR, SchemaError, prepare_schema};

/// Implements every persistence port.
#[derive(Clone)]
pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

pub async fn connect(url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(10))
        .connect(url)
        .await
}
