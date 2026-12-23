//! Builds the application from its settings.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use async_trait::async_trait;
use mnemosyne_core::App;
use mnemosyne_core::ports::{Authenticator, Ports};
use mnemosyne_postgres::{PgEmbeddingStore, PgJobQueue, PgOAuthStore, PgStore};
use sqlx::PgPool;

use crate::auth::{ApiKeyAuthenticator, TokenAuthenticator};
use crate::cipher::TokenCipher;
use crate::config::Settings;
use crate::github::{AppAuthenticator, GitHubClient};
use crate::mcp::OAuth;
use crate::notifier::WebhookNotifier;
use crate::object_storage::{ObjectStorage, StorageSettings};
use crate::openai::{self, OpenAi};
use crate::rest::{Component, Probe};

const MAX_DATABASE_CONNECTIONS: u32 = 10;
/// How long a job of a worker that died stays claimed.
const JOB_LEASE: Duration = Duration::from_secs(120);

/// What the interfaces and the worker run on.
pub struct Services {
    pub app: Arc<App>,
    pub authenticator: Arc<dyn Authenticator>,
    pub oauth: Option<OAuth>,
    pub queue: Arc<PgJobQueue>,
    pub components: Vec<Component>,
}

/// Connect to the database, bring its schema up to date, and build everything else.
pub async fn build(settings: &Settings) -> anyhow::Result<Services> {
    let pool = mnemosyne_postgres::connect(&settings.database_url, MAX_DATABASE_CONNECTIONS)
        .await
        .context("cannot connect to the database")?;
    if settings.run_migrations_on_boot {
        mnemosyne_postgres::prepare_schema(&pool).await.context("cannot prepare the database")?;
    }
    let http = crate::http::client()?;
    let storage = Arc::new(object_storage(http.clone(), settings)?);
    let queue = Arc::new(PgJobQueue::new(pool.clone(), JOB_LEASE));
    let store = Arc::new(PgStore::new(pool.clone()));
    let ports = ports(settings, http.clone(), &pool, &store, &storage, &queue)?;
    let oauth = OAuth::new(PgOAuthStore::new(pool.clone()), http.clone(), settings)?;
    let authenticator = ApiKeyAuthenticator::new(
        store,
        Arc::new(TokenAuthenticator::new(http, &settings.auth)),
        settings.auth.required_entitlement.clone(),
    );
    Ok(Services {
        app: Arc::new(App::new(ports, settings.app())),
        authenticator: Arc::new(authenticator),
        oauth,
        queue,
        components: vec![
            Component {
                name: "database",
                probe: Arc::new(Query { pool: pool.clone(), sql: "SELECT 1" }),
            },
            Component {
                name: "queue",
                probe: Arc::new(Query { pool, sql: "SELECT 1 FROM jobs LIMIT 1" }),
            },
            Component { name: "object_storage", probe: storage },
        ],
    })
}

fn object_storage(http: reqwest::Client, settings: &Settings) -> anyhow::Result<ObjectStorage> {
    let storage = &settings.storage;
    let settings = StorageSettings {
        endpoint: &storage.endpoint,
        secure: storage.secure,
        bucket: &storage.bucket,
        access_key: &storage.access_key,
        secret_key: &storage.secret_key,
    };
    ObjectStorage::new(http, &settings).context("the object storage settings are not valid")
}

fn ports(
    settings: &Settings,
    http: reqwest::Client,
    pool: &PgPool,
    store: &Arc<PgStore>,
    storage: &Arc<ObjectStorage>,
    queue: &Arc<PgJobQueue>,
) -> anyhow::Result<Ports> {
    let models = Arc::new(OpenAi::new(http.clone(), openai::API_URL, settings.openai.clone()));
    let github = &settings.github;
    let notifier = WebhookNotifier::new(
        http.clone(),
        &settings.alerts.webhook_url,
        settings.environment.is_local(),
    )
    .context("the alert webhook URL is not allowed")?;
    Ok(Ports {
        connections: store.clone(),
        repositories: store.clone(),
        documents: store.clone(),
        openspec: store.clone(),
        issues: store.clone(),
        pull_requests: store.clone(),
        files: store.clone(),
        source_chunks: store.clone(),
        milestones: store.clone(),
        sync_jobs: store.clone(),
        sync_runs: store.clone(),
        organizations: store.clone(),
        context_packs: store.clone(),
        metrics: store.clone(),
        metrics_history: store.clone(),
        readiness_history: store.clone(),
        memories: store.clone(),
        audit: store.clone(),
        api_keys: store.clone(),
        webhook_deliveries: store.clone(),
        queue: queue.clone(),
        embeddings: Arc::new(PgEmbeddingStore::new(pool.clone(), models.clone())),
        github: Arc::new(GitHubClient::new(
            http.clone(),
            &github.api_base_url,
            github.rate_limit_max_wait,
            storage.clone(),
        )),
        github_app: Arc::new(AppAuthenticator::new(http, &github.api_base_url)),
        cipher: Arc::new(TokenCipher::new(&settings.token_encryption_key)?),
        answerer: models,
        notifier: Arc::new(notifier),
    })
}

struct Query {
    pool: PgPool,
    sql: &'static str,
}

#[async_trait]
impl Probe for Query {
    async fn check(&self) -> anyhow::Result<()> {
        sqlx::query(self.sql).execute(&self.pool).await?;
        Ok(())
    }
}

#[async_trait]
impl Probe for ObjectStorage {
    async fn check(&self) -> anyhow::Result<()> {
        Self::check(self).await
    }
}
