//! Interfaces to storage and external services, implemented by the adapters.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::domain::entities::{
    AgentMemory, ApiKey, AuditRecord, ContextPack, Document, GitHubConnection, Issue,
    MetricsSnapshot, Milestone, OpenSpecChange, Organization, PullRequest, ReadinessSnapshot,
    Repository, SourceChunk, SourceFile, Symbol, SyncJob, SyncRun, Timestamp, WebhookDelivery,
};
use crate::domain::enums::{IndexingMode, RepositoryVisibility};
use crate::domain::identity::CallerIdentity;

pub type PortResult<T> = anyhow::Result<T>;
pub type GitHubResult<T> = Result<T, GitHubError>;

/// Every port the use cases need.
#[derive(Clone)]
pub struct Ports {
    pub connections: Arc<dyn ConnectionStore>,
    pub repositories: Arc<dyn RepositoryStore>,
    pub documents: Arc<dyn DocumentStore>,
    pub openspec: Arc<dyn OpenSpecStore>,
    pub issues: Arc<dyn IssueStore>,
    pub pull_requests: Arc<dyn PullRequestStore>,
    pub files: Arc<dyn FileStore>,
    pub source_chunks: Arc<dyn SourceChunkStore>,
    pub milestones: Arc<dyn MilestoneStore>,
    pub sync_jobs: Arc<dyn SyncJobStore>,
    pub sync_runs: Arc<dyn SyncRunStore>,
    pub organizations: Arc<dyn OrganizationStore>,
    pub context_packs: Arc<dyn ContextPackStore>,
    pub metrics: Arc<dyn MetricsStore>,
    pub metrics_history: Arc<dyn MetricsHistoryStore>,
    pub readiness_history: Arc<dyn ReadinessHistoryStore>,
    pub memories: Arc<dyn MemoryStore>,
    pub audit: Arc<dyn AuditStore>,
    pub api_keys: Arc<dyn ApiKeyStore>,
    pub webhook_deliveries: Arc<dyn WebhookDeliveryStore>,
    pub queue: Arc<dyn JobQueue>,
    pub embeddings: Arc<dyn EmbeddingStore>,
    pub github: Arc<dyn GitHub>,
    pub github_app: Arc<dyn GitHubAppAuth>,
    pub cipher: Arc<dyn Cipher>,
    pub answerer: Arc<dyn Answerer>,
    pub notifier: Arc<dyn Notifier>,
}

// -- persistence ---------------------------------------------------------------

#[async_trait]
pub trait ConnectionStore: Send + Sync {
    async fn save(&self, connection: &GitHubConnection) -> PortResult<()>;
    async fn get(&self, id: Uuid) -> PortResult<Option<GitHubConnection>>;
    async fn get_by_owner(&self, owner: &str) -> PortResult<Option<GitHubConnection>>;
    /// Ordered by owner.
    async fn list_all(&self) -> PortResult<Vec<GitHubConnection>>;
    /// Deletes the connection and everything indexed through it.
    async fn delete(&self, id: Uuid) -> PortResult<()>;
}

/// Reads return only repositories in the current organization scope.
#[async_trait]
pub trait RepositoryStore: Send + Sync {
    async fn save(&self, repository: &Repository) -> PortResult<()> {
        self.save_many(std::slice::from_ref(repository)).await
    }
    /// Matches existing rows by id, then by GitHub id.
    async fn save_many(&self, repositories: &[Repository]) -> PortResult<()>;
    async fn get(&self, id: Uuid) -> PortResult<Option<Repository>>;
    async fn get_by_full_name(&self, full_name: &str) -> PortResult<Option<Repository>>;
    /// Ordered by full name, ignoring case.
    async fn list_all(&self, enabled_only: bool) -> PortResult<Vec<Repository>>;
}

#[async_trait]
pub trait DocumentStore: Send + Sync {
    /// Matches an existing row by repository and path, and keeps its id.
    async fn save(&self, document: &Document) -> PortResult<()>;
    async fn get(&self, id: Uuid) -> PortResult<Option<Document>>;
    async fn get_by_path(&self, repository_id: Uuid, path: &str) -> PortResult<Option<Document>>;
    /// Ordered by path. `content` is always `None`: read it with `get`.
    async fn list_without_content(&self, repository_id: Uuid) -> PortResult<Vec<Document>>;
    /// Deletes documents whose path is not in `seen_paths`.
    async fn delete_missing(
        &self,
        repository_id: Uuid,
        seen_paths: &HashSet<String>,
    ) -> PortResult<u64>;
}

#[async_trait]
pub trait OpenSpecStore: Send + Sync {
    /// Matches an existing row by repository and change id.
    async fn save(&self, change: &OpenSpecChange) -> PortResult<()>;
    /// Ordered by change id.
    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<OpenSpecChange>>;
}

/// Optional filters for issue and pull-request listings.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkItemFilter<'a> {
    pub state: Option<&'a str>,
    /// Issues only.
    pub label: Option<&'a str>,
    /// Pull requests only.
    pub author: Option<&'a str>,
    /// Bodies can be large: without this, `body` is always `None`.
    pub with_body: bool,
}

impl WorkItemFilter<'_> {
    pub const OPEN: Self =
        Self { state: Some("open"), label: None, author: None, with_body: false };
    pub const WITH_BODY: Self = Self { state: None, label: None, author: None, with_body: true };
}

#[async_trait]
pub trait IssueStore: Send + Sync {
    /// Matches existing rows by repository and number, and keeps their ids.
    async fn save_many(&self, issues: &[Issue]) -> PortResult<()>;
    async fn get_by_number(&self, repository_id: Uuid, number: i64) -> PortResult<Option<Issue>>;
    /// Newest number first.
    async fn list(&self, repository_id: Uuid, filter: WorkItemFilter<'_>)
    -> PortResult<Vec<Issue>>;
}

#[async_trait]
pub trait PullRequestStore: Send + Sync {
    /// Matches existing rows by repository and number, and keeps their ids.
    async fn save_many(&self, pull_requests: &[PullRequest]) -> PortResult<()>;
    async fn get_by_number(
        &self,
        repository_id: Uuid,
        number: i64,
    ) -> PortResult<Option<PullRequest>>;
    /// Newest number first.
    async fn list(
        &self,
        repository_id: Uuid,
        filter: WorkItemFilter<'_>,
    ) -> PortResult<Vec<PullRequest>>;
}

#[async_trait]
pub trait FileStore: Send + Sync {
    /// Replaces the tree. A file with the same path and sha keeps its id and captured content.
    async fn replace_tree(&self, repository_id: Uuid, files: &[SourceFile]) -> PortResult<()>;
    /// Ordered by path. `content` is always `None`: use `get` or `list_with_content`.
    async fn list_without_content(&self, repository_id: Uuid) -> PortResult<Vec<SourceFile>>;
    async fn list_with_content(&self, repository_id: Uuid) -> PortResult<Vec<SourceFile>>;
    async fn get(&self, id: Uuid) -> PortResult<Option<SourceFile>>;
    async fn get_by_path(&self, repository_id: Uuid, path: &str) -> PortResult<Option<SourceFile>>;
    /// Updates only the content columns.
    async fn save_content(&self, file: &SourceFile) -> PortResult<()>;
}

#[async_trait]
pub trait SourceChunkStore: Send + Sync {
    /// An empty slice deletes the file's chunks.
    async fn replace_for_file(&self, file_id: Uuid, chunks: &[SourceChunk]) -> PortResult<()>;
    /// Chunks ordered by start line, optionally only those with this exact symbol name.
    async fn list_symbols(
        &self,
        repository_id: Uuid,
        name: Option<&str>,
    ) -> PortResult<Vec<Symbol>>;
}

#[async_trait]
pub trait MilestoneStore: Send + Sync {
    async fn replace_for_repository(
        &self,
        repository_id: Uuid,
        milestones: &[Milestone],
    ) -> PortResult<()>;
    /// Ordered by number.
    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<Milestone>>;
    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<Milestone>>>;
}

#[async_trait]
pub trait SyncJobStore: Send + Sync {
    async fn save(&self, job: &SyncJob) -> PortResult<()>;
    async fn get(&self, id: Uuid) -> PortResult<Option<SyncJob>>;
    /// The most recently started job; jobs that have not started come last.
    async fn get_latest(&self, repository_id: Uuid) -> PortResult<Option<SyncJob>>;
    async fn list_recent(&self, limit: i64) -> PortResult<Vec<SyncJob>>;
}

#[async_trait]
pub trait SyncRunStore: Send + Sync {
    async fn record(&self, run: &SyncRun) -> PortResult<()>;
    async fn list_recent(&self, limit: i64) -> PortResult<Vec<SyncRun>>;
}

#[async_trait]
pub trait OrganizationStore: Send + Sync {
    /// Adds unknown organizations; leaves known ones unchanged.
    async fn add_missing(&self, logins: &[String], sync_enabled: bool) -> PortResult<()>;
    async fn list_all(&self) -> PortResult<Vec<Organization>>;
    async fn set_enabled(&self, login: &str, enabled: bool) -> PortResult<Option<Organization>>;
}

#[async_trait]
pub trait ContextPackStore: Send + Sync {
    async fn save(&self, pack: &ContextPack) -> PortResult<()>;
    /// A pack built for the same question from the same sync.
    async fn find_cached(
        &self,
        repository_id: Uuid,
        query: &str,
        mode: IndexingMode,
        sync_timestamp: Option<Timestamp>,
    ) -> PortResult<Option<ContextPack>>;
}

/// Metrics of a repository as stored. Rows written by older releases may lack fields.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredMetrics {
    pub issue_metrics: Value,
    pub pr_metrics: Value,
    pub summary: Value,
    pub computed_at: Timestamp,
}

#[async_trait]
pub trait MetricsStore: Send + Sync {
    async fn save(&self, repository_id: Uuid, metrics: &StoredMetrics) -> PortResult<()>;
    async fn get(&self, repository_id: Uuid) -> PortResult<Option<StoredMetrics>>;
    async fn list_all(&self) -> PortResult<HashMap<Uuid, StoredMetrics>>;
}

#[async_trait]
pub trait MetricsHistoryStore: Send + Sync {
    /// Replaces the repository's snapshot of the same day.
    async fn record(&self, snapshot: &MetricsSnapshot) -> PortResult<()>;
    /// Oldest first.
    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<MetricsSnapshot>>;
    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<MetricsSnapshot>>>;
    async fn prune(&self, retention_days: i64) -> PortResult<u64>;
}

#[async_trait]
pub trait ReadinessHistoryStore: Send + Sync {
    /// Replaces the repository's snapshot of the same day.
    async fn record(&self, snapshot: &ReadinessSnapshot) -> PortResult<()>;
    /// Oldest first.
    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<ReadinessSnapshot>>;
    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<ReadinessSnapshot>>>;
    async fn prune(&self, retention_days: i64) -> PortResult<u64>;
}

/// Which memories to list.
#[derive(Debug, Clone, Copy)]
pub struct MemoryFilter<'a> {
    pub kind: Option<&'a str>,
    /// Literal text to find in the content, ignoring case.
    pub query: Option<&'a str>,
    pub limit: i64,
}

#[async_trait]
pub trait MemoryStore: Send + Sync {
    async fn save(&self, memory: &AgentMemory) -> PortResult<()>;
    async fn get(&self, id: Uuid) -> PortResult<Option<AgentMemory>>;
    /// Newest first.
    async fn list_for_repository(
        &self,
        repository_id: Uuid,
        filter: MemoryFilter<'_>,
    ) -> PortResult<Vec<AgentMemory>>;
    /// Newest first. Empty for organizations outside the current scope.
    async fn list_for_organization(
        &self,
        organization: &str,
        filter: MemoryFilter<'_>,
    ) -> PortResult<Vec<AgentMemory>>;
    async fn delete(&self, id: Uuid) -> PortResult<bool>;
}

#[async_trait]
pub trait AuditStore: Send + Sync {
    async fn record(&self, entry: &AuditRecord) -> PortResult<()>;
    async fn list_recent(&self, limit: i64) -> PortResult<Vec<AuditRecord>>;
}

#[async_trait]
pub trait ApiKeyStore: Send + Sync {
    async fn save(&self, key: &ApiKey) -> PortResult<()>;
    async fn get_by_hash(&self, key_hash: &str) -> PortResult<Option<ApiKey>>;
    /// Newest first.
    async fn list_all(&self) -> PortResult<Vec<ApiKey>>;
    async fn revoke(&self, id: Uuid) -> PortResult<bool>;
    async fn delete(&self, id: Uuid) -> PortResult<bool>;
}

#[async_trait]
pub trait WebhookDeliveryStore: Send + Sync {
    async fn exists(&self, delivery_id: &str) -> PortResult<bool>;
    async fn record(&self, delivery: &WebhookDelivery) -> PortResult<()>;
    async fn list_recent(&self, limit: i64) -> PortResult<Vec<WebhookDelivery>>;
}

// -- jobs ------------------------------------------------------------------------

/// Work done outside a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "name", content = "payload", rename_all = "snake_case")]
pub enum Job {
    SyncRepository { repository_id: Uuid, job_id: Uuid },
    DeleteConnection { connection_id: Uuid },
}

/// Never runs two syncs of one repository at the same time: a second one waits.
#[async_trait]
pub trait JobQueue: Send + Sync {
    async fn enqueue(&self, job: &Job, delay_seconds: f64) -> PortResult<()>;
    /// Whether a sync of the repository is running now.
    async fn is_syncing(&self, repository_id: Uuid) -> PortResult<bool>;
}

// -- search and language models ----------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentMatch {
    pub repository_id: Uuid,
    pub document_id: Uuid,
    pub path: String,
    pub title: String,
    pub doc_type: String,
    pub excerpt: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeMatch {
    pub repository_id: Uuid,
    pub chunk_id: Uuid,
    pub file_id: Uuid,
    pub path: String,
    pub symbol_name: Option<String>,
    pub chunk_type: String,
    pub start_line: i32,
    pub end_line: i32,
    pub excerpt: String,
    pub score: f64,
}

/// Repositories a semantic search covers. It bypasses `RepositoryStore`, so the caller
/// must apply the organization scope.
#[derive(Debug, Clone, Copy)]
pub enum SearchScope<'a> {
    Everything,
    Repositories(&'a [Uuid]),
}

/// Turns text into vectors.
#[async_trait]
pub trait Embedder: Send + Sync {
    /// One vector per text, in order.
    async fn embed(&self, texts: &[&str]) -> PortResult<Vec<Vec<f32>>>;
}

#[async_trait]
pub trait EmbeddingStore: Send + Sync {
    /// Replaces the document's embeddings.
    async fn embed_document(
        &self,
        document_id: Uuid,
        repository_id: Uuid,
        chunks: &[String],
    ) -> PortResult<()>;
    async fn embed_source_chunks(&self, chunks: &[SourceChunk]) -> PortResult<()>;
    /// Best match first.
    async fn search_documents(
        &self,
        scope: SearchScope<'_>,
        query: &str,
        limit: i64,
    ) -> PortResult<Vec<DocumentMatch>>;
    /// Best match first.
    async fn search_code(
        &self,
        scope: SearchScope<'_>,
        query: &str,
        limit: i64,
    ) -> PortResult<Vec<CodeMatch>>;
}

#[async_trait]
pub trait Answerer: Send + Sync {
    /// Answers from the given context only.
    async fn answer(&self, question: &str, context: &[String]) -> PortResult<String>;
}

// -- GitHub ------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    /// GitHub rejected the credential.
    #[error("{0}")]
    Unauthorized(String),
    #[error("{0}")]
    NotFound(String),
    /// The limit resets later than the client is willing to wait.
    #[error("{0}")]
    RateLimited(String),
    /// App credentials rejected, or no installation token could be issued.
    #[error("{0}")]
    App(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

/// The account a credential belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialInfo {
    pub login: String,
    pub owner_type: String,
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RepositoryData {
    pub github_id: i64,
    pub full_name: String,
    pub description: Option<String>,
    pub visibility: RepositoryVisibility,
    pub default_branch: String,
    pub primary_language: Option<String>,
    pub archived: bool,
    pub updated_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: String,
    pub sha: String,
    pub size: i64,
    pub is_binary: bool,
}

/// GitHub serves pull requests through the issues API too.
#[derive(Debug, Clone, PartialEq)]
pub enum IssueOrPullRequest {
    Issue(Box<Issue>),
    PullRequest,
}

/// A repository to read, and the token to read it with.
#[derive(Clone, Copy)]
pub struct RepositoryAccess<'a> {
    pub token: &'a str,
    pub full_name: &'a str,
    /// Set as the owner of the returned entities.
    pub repository_id: Uuid,
}

#[async_trait]
pub trait GitHub: Send + Sync {
    async fn validate_token(&self, token: &str) -> GitHubResult<CredentialInfo>;
    async fn validate_installation_token(
        &self,
        token: &str,
        owner: Option<&str>,
    ) -> GitHubResult<CredentialInfo>;
    async fn list_repositories(&self, token: &str) -> GitHubResult<Vec<RepositoryData>>;
    async fn list_installation_repositories(
        &self,
        token: &str,
    ) -> GitHubResult<Vec<RepositoryData>>;
    async fn rate_limit(&self, token: &str) -> GitHubResult<Value>;
    async fn repository(&self, access: RepositoryAccess<'_>) -> GitHubResult<RepositoryData>;
    async fn file_content(&self, access: RepositoryAccess<'_>, path: &str) -> GitHubResult<String>;
    async fn tree(
        &self,
        access: RepositoryAccess<'_>,
        branch: &str,
    ) -> GitHubResult<Vec<TreeEntry>>;
    /// Issues only: pull requests are left out.
    async fn issues(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<Issue>>;
    async fn issue(
        &self,
        access: RepositoryAccess<'_>,
        number: i64,
    ) -> GitHubResult<IssueOrPullRequest>;
    async fn pull_requests(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<PullRequest>>;
    async fn pull_request(
        &self,
        access: RepositoryAccess<'_>,
        number: i64,
    ) -> GitHubResult<PullRequest>;
    async fn milestones(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<Milestone>>;
    async fn has_releases(&self, access: RepositoryAccess<'_>) -> GitHubResult<bool>;
    /// Open alerts by severity, or `None` when alerts are not readable.
    async fn vulnerabilities(&self, access: RepositoryAccess<'_>) -> GitHubResult<Option<Value>>;
}

/// Credentials of an App created from a manifest.
#[derive(Clone)]
pub struct AppCredentials {
    pub app_id: String,
    pub private_key_pem: String,
    pub webhook_secret: String,
    pub owner_login: String,
    pub html_url: String,
}

#[async_trait]
pub trait GitHubAppAuth: Send + Sync {
    /// A short-lived installation token, cached until shortly before it expires.
    async fn installation_token(
        &self,
        app_id: &str,
        installation_id: &str,
        private_key_pem: &str,
    ) -> GitHubResult<String>;
    /// Exchanges the one-time code of the manifest flow.
    async fn convert_manifest_code(&self, code: &str) -> GitHubResult<AppCredentials>;
}

// -- security and notifications ------------------------------------------------------

pub trait Cipher: Send + Sync {
    fn encrypt(&self, plaintext: &str) -> PortResult<Vec<u8>>;
    fn decrypt(&self, ciphertext: &[u8]) -> PortResult<String>;
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("{0}")]
    InvalidToken(String),
    /// The identity provider cannot be reached.
    #[error("{0}")]
    Unavailable(String),
}

#[async_trait]
pub trait Authenticator: Send + Sync {
    /// `force_introspection` asks the identity provider even for a locally valid token, so
    /// that revoked tokens are refused on administrative operations.
    async fn verify(
        &self,
        token: &str,
        force_introspection: bool,
    ) -> Result<CallerIdentity, AuthError>;
}

#[async_trait]
pub trait Notifier: Send + Sync {
    fn is_configured(&self) -> bool;
    /// Whether the alert was delivered. Failures are logged, not returned.
    async fn send(&self, payload: &Value) -> bool;
}
