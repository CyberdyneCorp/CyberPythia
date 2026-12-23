//! Request and response bodies.

use mnemosyne_core::app::{Answer, Citation, ConnectionHealth, ConnectionView};
use mnemosyne_core::domain::entities::{
    ApiKey, ContextPack, DocRef, Document, FileRef, Issue, OpenSpecChange, OpenSpecRef,
    PullRequest, Repository, SourceChunkRef, SourceFile, SyncJob, SyncRun, SyncStepResult,
    Timestamp, WebhookDelivery, WorkItemRef,
};
use mnemosyne_core::domain::enums::{
    ConnectionStatus, IndexingMode, IssueState, PullRequestState, RepositoryVisibility, SyncStatus,
    SyncStep,
};
use mnemosyne_core::ports::{CodeMatch, DocumentMatch};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use utoipa::openapi::{RefOr, Schema};
use utoipa::{IntoParams, PartialSchema, ToSchema};
use uuid::Uuid;

use super::extract::{Integer, List, Text, date_time};

const MAX_PAGE_SIZE: i64 = 100;

/// How many results to return.
pub type Limit<const DEFAULT: i64> = Integer<1, MAX_PAGE_SIZE, DEFAULT>;

/// A point in time, written as `2026-07-10T12:00:00Z` with microseconds only if there are any.
#[derive(Debug, Clone, Copy)]
pub struct UtcTime(Timestamp);

impl From<Timestamp> for UtcTime {
    fn from(at: Timestamp) -> Self {
        Self(at)
    }
}

impl Serialize for UtcTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_fraction = self.0.timestamp_subsec_micros() != 0;
        let format = if has_fraction { "%FT%T%.6fZ" } else { "%FT%TZ" };
        serializer.collect_str(&self.0.format(format))
    }
}

impl ToSchema for UtcTime {}

impl PartialSchema for UtcTime {
    fn schema() -> RefOr<Schema> {
        date_time()
    }
}

// -- pages -------------------------------------------------------------------------

pub type PageNumber = Integer<1, { i64::MAX }, 1>;

#[derive(Deserialize, IntoParams)]
pub struct PageQuery {
    #[serde(default)]
    #[param(inline)]
    pub page: PageNumber,
    #[serde(default)]
    #[param(inline)]
    pub page_size: Limit<50>,
}

#[derive(Deserialize, IntoParams)]
pub struct FilePageQuery {
    #[serde(default)]
    #[param(inline)]
    pub page: PageNumber,
    #[serde(default)]
    #[param(inline)]
    pub page_size: Limit<100>,
}

#[derive(Serialize, ToSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub page: i64,
    pub page_size: i64,
    pub next_page: Option<i64>,
}

impl<T> Page<T> {
    pub fn of<E: Into<T>, const DEFAULT: i64>(
        all: Vec<E>,
        page: PageNumber,
        page_size: Limit<DEFAULT>,
    ) -> Self {
        let start = (page.size() - 1).saturating_mul(page_size.size());
        let has_more = all.len() > start.saturating_add(page_size.size());
        Self {
            items: all.into_iter().skip(start).take(page_size.size()).map(Into::into).collect(),
            page: page.get(),
            page_size: page_size.get(),
            next_page: has_more.then(|| page.get() + 1),
        }
    }
}

/// Convert every item.
pub fn all<T: From<E>, E>(items: Vec<E>) -> Vec<T> {
    items.into_iter().map(T::from).collect()
}

// -- GitHub connections --------------------------------------------------------------

#[derive(Deserialize, ToSchema)]
pub struct ConnectRequest {
    // Doc comments on inlined fields would make `utoipa` describe them as objects.
    #[schema(inline)]
    pub token: Text<8>,
}

#[derive(Deserialize, ToSchema)]
pub struct AppConnectRequest {
    #[schema(inline)]
    pub app_id: Text<1>,
    #[schema(inline)]
    pub installation_id: Text<1>,
    #[schema(inline)]
    pub private_key: Text<40>,
    #[schema(inline)]
    pub webhook_secret: Text<1>,
}

#[derive(Serialize, ToSchema)]
pub struct ConnectionResponse {
    id: Uuid,
    owner: String,
    owner_type: String,
    kind: &'static str,
    token_hint: String,
    permissions: Vec<String>,
    #[schema(value_type = String)]
    status: ConnectionStatus,
    installation_id: Option<String>,
    repository_count: usize,
}

impl From<ConnectionView> for ConnectionResponse {
    fn from(view: ConnectionView) -> Self {
        Self {
            id: view.id,
            owner: view.owner,
            owner_type: view.owner_type,
            kind: view.kind.as_str(),
            token_hint: view.token_hint,
            permissions: view.permissions,
            status: view.status,
            installation_id: view.installation_id,
            repository_count: view.repository_count,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct ConnectionDeleteResponse {
    /// Repositories that will be deleted with the connection.
    pub repository_count: usize,
}

#[derive(Serialize, ToSchema)]
pub struct ConnectionTestResponse {
    ok: bool,
    #[schema(value_type = String)]
    status: ConnectionStatus,
    permissions: Option<Vec<String>>,
    #[schema(value_type = Option<std::collections::HashMap<String, i64>>)]
    rate_limit: Option<Value>,
}

impl From<ConnectionHealth> for ConnectionTestResponse {
    fn from(health: ConnectionHealth) -> Self {
        match health {
            ConnectionHealth::Working { status, permissions, rate_limit } => Self {
                ok: true,
                status,
                permissions: Some(permissions),
                rate_limit: Some(rate_limit),
            },
            ConnectionHealth::Broken => Self {
                ok: false,
                status: ConnectionStatus::Broken,
                permissions: None,
                rate_limit: None,
            },
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct OrganizationResponse {
    pub login: String,
    pub sync_enabled: bool,
    pub total_repos: usize,
    pub enabled_repos: usize,
}

#[derive(Deserialize, ToSchema)]
pub struct OrganizationUpdateRequest {
    pub sync_enabled: bool,
}

// -- administration ------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct WebhookDeliveryResponse {
    delivery_id: String,
    event: String,
    action: Option<String>,
    repository_full_name: Option<String>,
    outcome: String,
    #[schema(inline)]
    received_at: UtcTime,
}

impl From<WebhookDelivery> for WebhookDeliveryResponse {
    fn from(delivery: WebhookDelivery) -> Self {
        Self {
            delivery_id: delivery.delivery_id,
            event: delivery.event,
            action: delivery.action,
            repository_full_name: delivery.repository_full_name,
            outcome: delivery.outcome,
            received_at: delivery.received_at.into(),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct SyncRunResponse {
    id: Uuid,
    trigger: String,
    #[schema(inline)]
    started_at: UtcTime,
    #[schema(inline)]
    finished_at: UtcTime,
    discovered: i64,
    newly_enabled: i64,
    skipped_archived: i64,
    enqueued: i64,
    skipped: i64,
    failed: i64,
}

impl From<SyncRun> for SyncRunResponse {
    fn from(run: SyncRun) -> Self {
        Self {
            id: run.id,
            trigger: run.trigger,
            started_at: run.started_at.into(),
            finished_at: run.finished_at.into(),
            discovered: run.discovered,
            newly_enabled: run.newly_enabled,
            skipped_archived: run.skipped_archived,
            enqueued: run.enqueued,
            skipped: run.skipped,
            failed: run.failed,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct SyncJobSummaryResponse {
    id: Uuid,
    repository_id: Uuid,
    repository_full_name: Option<String>,
    #[schema(value_type = String)]
    mode: IndexingMode,
    #[schema(value_type = String)]
    status: SyncStatus,
    triggered_by: Option<String>,
    #[schema(inline)]
    started_at: Option<UtcTime>,
    #[schema(inline)]
    finished_at: Option<UtcTime>,
    errors: Vec<String>,
}

impl SyncJobSummaryResponse {
    pub fn new(job: SyncJob, repository_full_name: Option<String>) -> Self {
        let errors = job.steps.into_iter().filter_map(|step| step.error);
        Self {
            id: job.id,
            repository_id: job.repository_id,
            repository_full_name,
            mode: job.mode,
            status: job.status,
            triggered_by: job.triggered_by,
            started_at: job.started_at.map(Into::into),
            finished_at: job.finished_at.map(Into::into),
            errors: errors.filter(|error| !error.is_empty()).collect(),
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct ApiKeyCreateRequest {
    #[schema(inline)]
    pub label: Text<1, 200>,
    #[schema(inline)]
    pub expires_in_days: Option<Integer<1, 3650>>,
    /// Limits the key to these organizations. Omit for a key without a limit.
    #[schema(value_type = Option<Vec<String>>, min_items = 1)]
    pub allowed_organizations: Option<List<String, 1>>,
}

/// A key without its secret.
#[derive(Serialize, ToSchema)]
pub struct ApiKeyResponse {
    id: Uuid,
    label: String,
    prefix: String,
    created_by: String,
    #[schema(inline)]
    created_at: UtcTime,
    #[schema(inline)]
    expires_at: Option<UtcTime>,
    revoked: bool,
    allowed_organizations: Option<Vec<String>>,
}

impl From<ApiKey> for ApiKeyResponse {
    fn from(key: ApiKey) -> Self {
        Self {
            id: key.id,
            label: key.label,
            prefix: key.prefix,
            created_by: key.created_by,
            created_at: key.created_at.into(),
            expires_at: key.expires_at.map(Into::into),
            revoked: key.revoked,
            allowed_organizations: key.allowed_organizations,
        }
    }
}

/// A new key. This is the only response that contains the secret.
#[derive(Serialize, ToSchema)]
pub struct ApiKeyCreatedResponse {
    pub key: String,
    #[serde(flatten)]
    pub metadata: ApiKeyResponse,
}

// -- repositories --------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct RepositoryResponse {
    id: Uuid,
    full_name: String,
    description: Option<String>,
    #[schema(value_type = String)]
    visibility: RepositoryVisibility,
    default_branch: String,
    primary_language: Option<String>,
    archived: bool,
    enabled: bool,
    #[schema(value_type = String)]
    indexing_mode: IndexingMode,
    #[schema(inline)]
    last_synced_at: Option<UtcTime>,
}

impl From<Repository> for RepositoryResponse {
    fn from(repository: Repository) -> Self {
        Self {
            id: repository.id,
            full_name: repository.full_name.into(),
            description: repository.description,
            visibility: repository.visibility,
            default_branch: repository.default_branch,
            primary_language: repository.primary_language,
            archived: repository.archived,
            enabled: repository.enabled,
            indexing_mode: repository.indexing_mode,
            last_synced_at: repository.last_synced_at.map(Into::into),
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct RepositorySelectionRequest {
    pub enabled: bool,
    #[schema(value_type = Option<String>,
        pattern = "^(docs_only|project_intelligence|code_metadata|code_context|full_context)$")]
    pub indexing_mode: Option<IndexingMode>,
}

/// Selects the listed repositories, or those of an organization. One of both is required.
#[derive(Deserialize, ToSchema)]
pub struct RepositorySelectionBulkRequest {
    pub enabled: bool,
    #[schema(value_type = Option<Vec<Uuid>>, max_items = 1000)]
    pub repository_ids: Option<List<Uuid, 0, 1000>>,
    #[schema(inline)]
    pub organization: Option<Text<0, 200>>,
    #[schema(value_type = Option<String>,
        pattern = "^(docs_only|project_intelligence|code_metadata|code_context|full_context)$")]
    pub indexing_mode: Option<IndexingMode>,
}

#[derive(Serialize, ToSchema)]
pub struct SyncJobResponse {
    id: Uuid,
    repository_id: Uuid,
    #[schema(value_type = String)]
    mode: IndexingMode,
    #[schema(value_type = String)]
    status: SyncStatus,
    steps: Vec<SyncStepResponse>,
    #[schema(inline)]
    started_at: Option<UtcTime>,
    #[schema(inline)]
    finished_at: Option<UtcTime>,
}

#[derive(Serialize, ToSchema)]
pub struct SyncStepResponse {
    #[schema(value_type = String)]
    step: SyncStep,
    #[schema(value_type = String)]
    status: SyncStatus,
    error: Option<String>,
    items_processed: i64,
}

impl From<SyncStepResult> for SyncStepResponse {
    fn from(result: SyncStepResult) -> Self {
        Self {
            step: result.step,
            status: result.status,
            error: result.error,
            items_processed: result.items_processed,
        }
    }
}

impl From<SyncJob> for SyncJobResponse {
    fn from(job: SyncJob) -> Self {
        Self {
            id: job.id,
            repository_id: job.repository_id,
            mode: job.mode,
            status: job.status,
            steps: all(job.steps),
            started_at: job.started_at.map(Into::into),
            finished_at: job.finished_at.map(Into::into),
        }
    }
}

// -- content -------------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct DocumentSummaryResponse {
    id: Uuid,
    path: String,
    r#type: &'static str,
    title: String,
    quarantined: bool,
    #[schema(inline)]
    captured_at: Option<UtcTime>,
}

impl From<Document> for DocumentSummaryResponse {
    fn from(document: Document) -> Self {
        Self {
            id: document.id,
            path: document.path,
            r#type: document.kind.as_str(),
            title: document.title,
            quarantined: document.quarantined,
            captured_at: document.captured_at.map(Into::into),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct DocumentResponse {
    /// `null` when the document is quarantined because it contains a secret.
    content: Option<String>,
    #[serde(flatten)]
    summary: DocumentSummaryResponse,
}

impl From<Document> for DocumentResponse {
    fn from(mut document: Document) -> Self {
        Self { content: document.content.take(), summary: document.into() }
    }
}

#[derive(Serialize, ToSchema)]
pub struct OpenSpecChangeResponse {
    change_id: String,
    path: String,
    status: &'static str,
    proposal: Option<String>,
    design: Option<String>,
    tasks: Option<String>,
    affected_specs: Vec<String>,
}

impl From<OpenSpecChange> for OpenSpecChangeResponse {
    fn from(change: OpenSpecChange) -> Self {
        Self {
            change_id: change.change_id,
            path: change.path,
            status: change.status.as_str(),
            proposal: change.proposal,
            design: change.design,
            tasks: change.tasks,
            affected_specs: change.affected_specs,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct IssueResponse {
    number: i64,
    title: String,
    #[schema(value_type = String)]
    state: IssueState,
    author: Option<String>,
    labels: Vec<String>,
    assignees: Vec<String>,
    #[schema(inline)]
    created_at: Option<UtcTime>,
    #[schema(inline)]
    closed_at: Option<UtcTime>,
    resolution_time_seconds: Option<f64>,
    comments_count: i64,
}

impl From<Issue> for IssueResponse {
    fn from(issue: Issue) -> Self {
        Self {
            resolution_time_seconds: issue.resolution_seconds(),
            number: issue.number,
            title: issue.title,
            state: issue.state,
            author: issue.author,
            labels: issue.labels,
            assignees: issue.assignees,
            created_at: issue.created_at.map(Into::into),
            closed_at: issue.closed_at.map(Into::into),
            comments_count: issue.comments_count,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct PullRequestResponse {
    number: i64,
    title: String,
    #[schema(value_type = String)]
    state: PullRequestState,
    merged: bool,
    author: Option<String>,
    reviewers: Vec<String>,
    #[schema(inline)]
    created_at: Option<UtcTime>,
    #[schema(inline)]
    merged_at: Option<UtcTime>,
    time_to_merge_seconds: Option<f64>,
    time_to_first_review_seconds: Option<f64>,
    additions: i64,
    deletions: i64,
}

impl From<PullRequest> for PullRequestResponse {
    fn from(pr: PullRequest) -> Self {
        Self {
            time_to_merge_seconds: pr.time_to_merge_seconds(),
            time_to_first_review_seconds: pr.time_to_first_review_seconds(),
            number: pr.number,
            title: pr.title,
            state: pr.state,
            merged: pr.merged,
            author: pr.author,
            reviewers: pr.reviewers,
            created_at: pr.created_at.map(Into::into),
            merged_at: pr.merged_at.map(Into::into),
            additions: pr.additions,
            deletions: pr.deletions,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct SourceFileResponse {
    path: String,
    extension: Option<String>,
    language: Option<String>,
    size_bytes: i64,
    is_binary: bool,
    is_important: bool,
    important_kind: Option<String>,
}

impl From<SourceFile> for SourceFileResponse {
    fn from(file: SourceFile) -> Self {
        Self {
            path: file.path,
            extension: file.extension,
            language: file.language,
            size_bytes: file.size_bytes,
            is_binary: file.is_binary,
            is_important: file.is_important,
            important_kind: file.important_kind,
        }
    }
}

/// Describes the result of the use case.
#[derive(ToSchema)]
#[expect(dead_code, reason = "only its schema is used")]
pub struct FileContentResponse {
    path: String,
    language: Option<String>,
    size_bytes: i64,
    content: String,
}

#[derive(Deserialize, ToSchema)]
pub struct MemoryCreateRequest {
    #[schema(inline)]
    pub content: Text<1, 8000>,
    /// A free-form category.
    #[schema(value_type = String, required = false, default = "note", max_length = 32)]
    pub kind: Option<Text<0, 32>>,
}

// -- search, answers and context packs -------------------------------------------------

/// How many matches to return.
pub type MatchLimit = Integer<1, 25, 8>;

#[derive(Deserialize, ToSchema)]
pub struct SearchRequest {
    #[schema(inline)]
    pub query: Text<2, 1000>,
    #[serde(default)]
    #[schema(inline)]
    pub limit: MatchLimit,
}

#[derive(Deserialize, ToSchema)]
pub struct CodeSearchRequest {
    #[schema(inline)]
    pub query: Text<2, 1000>,
    #[serde(default)]
    #[schema(inline)]
    pub limit: MatchLimit,
}

#[derive(Serialize, ToSchema)]
pub struct SearchMatchResponse {
    path: String,
    title: String,
    doc_type: String,
    excerpt: String,
    score: f64,
}

impl From<DocumentMatch> for SearchMatchResponse {
    fn from(found: DocumentMatch) -> Self {
        Self {
            path: found.path,
            title: found.title,
            doc_type: found.doc_type,
            excerpt: found.excerpt,
            score: found.score,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct CodeChunkMatchResponse {
    path: String,
    symbol_name: Option<String>,
    chunk_type: String,
    start_line: i32,
    end_line: i32,
    excerpt: String,
    score: f64,
}

impl From<CodeMatch> for CodeChunkMatchResponse {
    fn from(found: CodeMatch) -> Self {
        Self {
            path: found.path,
            symbol_name: found.symbol_name,
            chunk_type: found.chunk_type,
            start_line: found.start_line,
            end_line: found.end_line,
            excerpt: found.excerpt,
            score: found.score,
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct CompareRequest {
    #[schema(value_type = Vec<Uuid>, min_items = 1, max_items = 20)]
    pub repository_ids: List<Uuid, 1, 20>,
}

#[derive(Deserialize, ToSchema)]
pub struct AskRequest {
    #[schema(inline)]
    pub question: Text<3, 2000>,
}

#[derive(Serialize, ToSchema)]
pub struct AskResponse {
    answer: String,
    #[schema(value_type = Vec<Object>)]
    sources: Vec<Citation>,
    /// False when the indexed content does not cover the question.
    grounded: bool,
}

impl From<Answer> for AskResponse {
    fn from(answer: Answer) -> Self {
        Self { answer: answer.answer, sources: answer.sources, grounded: answer.grounded }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct ContextPackRequest {
    #[schema(inline)]
    pub query: Text<3, 2000>,
}

#[derive(Serialize, ToSchema)]
pub struct ContextPackResponse {
    id: Uuid,
    repository_id: Uuid,
    query: String,
    #[schema(value_type = String)]
    mode: IndexingMode,
    repository_summary: String,
    #[schema(value_type = Vec<Object>)]
    relevant_docs: Vec<DocRef>,
    #[schema(value_type = Vec<Object>)]
    relevant_openspec_changes: Vec<OpenSpecRef>,
    #[schema(value_type = Vec<Object>)]
    relevant_issues: Vec<WorkItemRef>,
    #[schema(value_type = Vec<Object>)]
    relevant_pull_requests: Vec<WorkItemRef>,
    #[schema(value_type = Vec<Object>)]
    relevant_files: Vec<FileRef>,
    #[schema(value_type = Vec<Object>)]
    source_chunks: Vec<SourceChunkRef>,
    risks: Vec<String>,
    suggested_next_steps: Vec<String>,
    excluded_categories: Vec<String>,
    #[schema(inline)]
    sync_timestamp: Option<UtcTime>,
    #[schema(inline)]
    created_at: Option<UtcTime>,
}

impl From<ContextPack> for ContextPackResponse {
    fn from(pack: ContextPack) -> Self {
        let content = pack.content;
        Self {
            id: pack.id,
            repository_id: pack.repository_id,
            query: pack.query,
            mode: pack.mode,
            repository_summary: content.repository_summary,
            relevant_docs: content.relevant_docs,
            relevant_openspec_changes: content.relevant_openspec_changes,
            relevant_issues: content.relevant_issues,
            relevant_pull_requests: content.relevant_pull_requests,
            relevant_files: content.relevant_files,
            source_chunks: content.source_chunks,
            risks: content.risks,
            suggested_next_steps: content.suggested_next_steps,
            excluded_categories: content.excluded_categories,
            sync_timestamp: pack.sync_timestamp.map(Into::into),
            created_at: pack.created_at.map(Into::into),
        }
    }
}
