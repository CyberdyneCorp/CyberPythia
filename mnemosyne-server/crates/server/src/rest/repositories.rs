//! Repositories: selection, syncs, indexed content, search and answers.

use std::sync::Arc;

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use mnemosyne_core::App;
use mnemosyne_core::app::{
    EnqueueSummary, FEATURE_DOCUMENT_PROMPT, MemoryOwner, NewMemory, Selection,
};
use mnemosyne_core::domain::entities::{Symbol, iso_format};
use mnemosyne_core::domain::enums::{IndexingMode, IssueState, PullRequestState};
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{MemoryFilter, WorkItemFilter};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::IntoParams;
use utoipa_axum::routes;
use uuid::Uuid;

use super::access::{Access, restricted};
use super::error::{ApiError, ApiResult};
use super::extract::{Json, Path, Query, Text};
use super::models::{
    AskRequest, AskResponse, CodeChunkMatchResponse, CodeSearchRequest, ContextPackRequest,
    ContextPackResponse, DocumentResponse, DocumentSummaryResponse, FileContentResponse,
    FilePageQuery, IssueResponse, Limit, MemoryCreateRequest, OpenSpecChangeResponse, Page,
    PageNumber, PageQuery, PullRequestResponse, RepositoryResponse, RepositorySelectionBulkRequest,
    RepositorySelectionRequest, SearchMatchResponse, SearchRequest, SourceFileResponse,
    SyncJobResponse, all,
};
use super::rate_limit::Bucket;
use super::{ApiState, Routes};

pub fn routes(api: &ApiState) -> Routes {
    let administration = Routes::new()
        .routes(routes!(discover))
        .routes(routes!(update_selection))
        .routes(routes!(bulk_update_selection))
        .routes(routes!(trigger_sync))
        .routes(routes!(trigger_sync_all));
    let changes = Routes::new().routes(routes!(create_memory)).routes(routes!(delete_memory));
    let with_language_model = Routes::new()
        .routes(routes!(search_docs))
        .routes(routes!(ask))
        .routes(routes!(feature_document))
        .routes(routes!(build_context_pack))
        .routes(routes!(code_search));
    restricted(api, Access::Entitled, Bucket::Default, content().merge(overviews()))
        .merge(restricted(api, Access::Entitled, Bucket::Llm, with_language_model))
        .merge(restricted(api, Access::Writer, Bucket::Default, changes))
        .merge(restricted(api, Access::Admin, Bucket::Default, administration))
}

fn content() -> Routes {
    Routes::new()
        .routes(routes!(list_docs))
        .routes(routes!(get_doc))
        .routes(routes!(list_openspec))
        .routes(routes!(list_issues))
        .routes(routes!(list_pull_requests))
        .routes(routes!(list_files))
        .routes(routes!(list_memories))
        .routes(routes!(list_symbols))
        .routes(routes!(file_content))
        .routes(routes!(related_files))
}

fn overviews() -> Routes {
    Routes::new()
        .routes(routes!(list_repositories))
        .routes(routes!(find_repositories))
        .routes(routes!(sync_status))
        .routes(routes!(summary))
        .routes(routes!(get_metrics))
        .routes(routes!(capabilities))
        .routes(routes!(readiness))
        .routes(routes!(readiness_history))
}

// -- selection and syncs ---------------------------------------------------------------

#[derive(Deserialize, IntoParams)]
struct RepositoryQuery {
    #[serde(default)]
    #[param(inline)]
    page: PageNumber,
    #[serde(default)]
    #[param(inline)]
    page_size: Limit<50>,
    #[serde(default)]
    #[param(default = false)]
    enabled_only: bool,
    #[param(inline)]
    organization: Option<Text<0, 200>>,
}

#[utoipa::path(get, path = "/api/v1/repos", tag = "repositories",
    params(RepositoryQuery), responses((status = 200, body = Page<RepositoryResponse>)))]
async fn list_repositories(
    State(app): State<Arc<App>>,
    Query(query): Query<RepositoryQuery>,
) -> ApiResult<Json<Page<RepositoryResponse>>> {
    let organization = query.organization.as_deref();
    let repositories = app.list_repositories(query.enabled_only, organization).await?;
    Ok(Json(Page::of(repositories, query.page, query.page_size)))
}

#[derive(Deserialize, IntoParams)]
struct FindQuery {
    query: String,
    #[serde(default)]
    #[param(inline)]
    limit: Limit<10>,
}

/// Repositories whose name resembles the query.
#[utoipa::path(get, path = "/api/v1/repos/find", tag = "repositories",
    params(FindQuery), responses((status = 200, body = Value)))]
async fn find_repositories(
    State(app): State<Arc<App>>,
    Query(query): Query<FindQuery>,
) -> ApiResult<Json<Value>> {
    let found = app.find_repositories(&query.query, query.limit.size()).await?;
    Ok(Json(json!({ "repositories": found })))
}

/// Look for repositories the connection can read.
#[utoipa::path(post, path = "/api/v1/repos/discover/{connection_id}", tag = "repositories",
    responses((status = 200, body = Vec<RepositoryResponse>)))]
async fn discover(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(connection_id): Path<Uuid>,
) -> ApiResult<Json<Vec<RepositoryResponse>>> {
    let repositories = app.discover(connection_id).await?;
    let target = connection_id.to_string();
    app.record_audit(Some(&caller), "repos.discover", Some(&target)).await?;
    Ok(Json(all(repositories)))
}

/// Choose whether a repository is indexed, and what is captured.
#[utoipa::path(patch, path = "/api/v1/repos/{repo_id}", tag = "repositories",
    responses((status = 200, body = RepositoryResponse)))]
async fn update_selection(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(repo_id): Path<Uuid>,
    Json(body): Json<RepositorySelectionRequest>,
) -> ApiResult<Json<RepositoryResponse>> {
    let selection = Selection { enabled: body.enabled, mode: body.indexing_mode };
    let repository = app.select_repository(repo_id, selection).await?;
    let target = format!(
        "{}:enabled={},mode={}",
        repository.full_name, body.enabled, repository.indexing_mode
    );
    app.record_audit(Some(&caller), "repos.selection", Some(&target)).await?;
    Ok(Json(repository.into()))
}

/// Choose for several repositories at once. Unknown ids are ignored.
#[utoipa::path(post, path = "/api/v1/repos/selection", tag = "repositories",
    responses((status = 200, body = Value)))]
async fn bulk_update_selection(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Json(body): Json<RepositorySelectionBulkRequest>,
) -> ApiResult<Json<Value>> {
    let selection = Selection { enabled: body.enabled, mode: body.indexing_mode };
    let organization = body.organization.as_deref().filter(|login| !login.is_empty());
    let ids = body.repository_ids.as_deref().unwrap_or_default();
    let (scope, updated) = match organization {
        Some(login) => (login.to_owned(), app.select_organization(login, selection).await?),
        None if ids.is_empty() => {
            let message = "provide either repository_ids or organization";
            return Err(ApiError::invalid_request(message));
        }
        None => (format!("{} ids", ids.len()), app.select_repositories(ids, selection).await?),
    };
    let mode = body.indexing_mode.map_or("unchanged", IndexingMode::as_str);
    let target = format!("scope={scope},enabled={},mode={mode},count={updated}", body.enabled);
    app.record_audit(Some(&caller), "repos.selection_bulk", Some(&target)).await?;
    Ok(Json(json!({ "updated": updated })))
}

#[utoipa::path(post, path = "/api/v1/repos/{repo_id}/sync", tag = "repositories",
    responses((status = 202, body = SyncJobResponse)))]
async fn trigger_sync(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<SyncJobResponse>)> {
    let job = app.trigger_sync(repo_id, &caller.subject, 0.0).await?;
    app.record_audit(Some(&caller), "repos.sync", Some(&repo_id.to_string())).await?;
    Ok((StatusCode::ACCEPTED, Json(job.into())))
}

#[derive(Deserialize, IntoParams)]
struct OrganizationQuery {
    organization: Option<String>,
}

/// Sync every enabled repository, optionally of one organization.
#[utoipa::path(post, path = "/api/v1/repos/sync-all", tag = "repositories",
    params(OrganizationQuery), responses((status = 202, body = Value)))]
async fn trigger_sync_all(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Query(query): Query<OrganizationQuery>,
) -> ApiResult<(StatusCode, Json<EnqueueSummary>)> {
    let organization = query.organization.as_deref();
    let stagger = app.settings.scheduled_sync_stagger_seconds;
    let summary = app.sync_all(&caller.subject, organization, stagger).await?;
    let target = organization.filter(|login| !login.is_empty()).unwrap_or("*");
    app.record_audit(Some(&caller), "repos.sync_all", Some(target)).await?;
    Ok((StatusCode::ACCEPTED, Json(summary)))
}

/// The latest sync, or `null` if there was none.
#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/sync-status", tag = "repositories",
    responses((status = 200, body = Option<SyncJobResponse>)))]
async fn sync_status(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<Json<Option<SyncJobResponse>>> {
    Ok(Json(app.sync_status(repo_id).await?.map(Into::into)))
}

// -- content -----------------------------------------------------------------------------
//
// Content is stored by repository id. Handlers first read the repository, which fails for
// repositories outside the caller's organizations.

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/summary", tag = "repositories",
    responses((status = 200, body = Value)))]
async fn summary(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let repository = app.repository(repo_id).await?;
    let metrics = app.ports.metrics.get(repo_id).await?;
    Ok(Json(json!({
        "repository": RepositoryResponse::from(repository),
        "summary": metrics.as_ref().map(|metrics| &metrics.summary),
        "computed_at": metrics.as_ref().map(|metrics| iso_format(metrics.computed_at)),
    })))
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/docs", tag = "repositories",
    params(PageQuery), responses((status = 200, body = Page<DocumentSummaryResponse>)))]
async fn list_docs(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Query(query): Query<PageQuery>,
) -> ApiResult<Json<Page<DocumentSummaryResponse>>> {
    app.repository(repo_id).await?;
    let documents = app.ports.documents.list_without_content(repo_id).await?;
    Ok(Json(Page::of(documents, query.page, query.page_size)))
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/docs/{doc_id}", tag = "repositories",
    responses((status = 200, body = DocumentResponse)))]
async fn get_doc(
    State(app): State<Arc<App>>,
    Path((repo_id, doc_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<DocumentResponse>> {
    app.repository(repo_id).await?;
    let document = app.ports.documents.get(doc_id).await?;
    let document = document.filter(|document| document.repository_id == repo_id);
    document
        .map(|document| Json(document.into()))
        .ok_or_else(|| ApiError::not_found(format!("document {doc_id} not found")))
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/openspec", tag = "repositories",
    responses((status = 200, body = Vec<OpenSpecChangeResponse>)))]
async fn list_openspec(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<Json<Vec<OpenSpecChangeResponse>>> {
    app.repository(repo_id).await?;
    Ok(Json(all(app.ports.openspec.list_by_repository(repo_id).await?)))
}

#[derive(Deserialize, IntoParams)]
struct IssueQuery {
    #[param(value_type = Option<String>, pattern = "^(open|closed)$")]
    state: Option<IssueState>,
    label: Option<String>,
    #[serde(default)]
    #[param(inline)]
    page: PageNumber,
    #[serde(default)]
    #[param(inline)]
    page_size: Limit<50>,
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/issues", tag = "repositories",
    params(IssueQuery), responses((status = 200, body = Page<IssueResponse>)))]
async fn list_issues(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Query(query): Query<IssueQuery>,
) -> ApiResult<Json<Page<IssueResponse>>> {
    app.repository(repo_id).await?;
    let filter = WorkItemFilter {
        state: query.state.map(IssueState::as_str),
        label: query.label.as_deref(),
        ..WorkItemFilter::default()
    };
    let issues = app.ports.issues.list(repo_id, filter).await?;
    Ok(Json(Page::of(issues, query.page, query.page_size)))
}

#[derive(Deserialize, IntoParams)]
struct PullRequestQuery {
    #[param(value_type = Option<String>, pattern = "^(open|closed|merged)$")]
    state: Option<PullRequestState>,
    author: Option<String>,
    #[serde(default)]
    #[param(inline)]
    page: PageNumber,
    #[serde(default)]
    #[param(inline)]
    page_size: Limit<50>,
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/pull-requests", tag = "repositories",
    params(PullRequestQuery), responses((status = 200, body = Page<PullRequestResponse>)))]
async fn list_pull_requests(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Query(query): Query<PullRequestQuery>,
) -> ApiResult<Json<Page<PullRequestResponse>>> {
    app.repository(repo_id).await?;
    let filter = WorkItemFilter {
        state: query.state.map(PullRequestState::as_str),
        author: query.author.as_deref(),
        ..WorkItemFilter::default()
    };
    let pull_requests = app.ports.pull_requests.list(repo_id, filter).await?;
    Ok(Json(Page::of(pull_requests, query.page, query.page_size)))
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/files", tag = "repositories",
    params(FilePageQuery), responses((status = 200, body = Page<SourceFileResponse>)))]
async fn list_files(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Query(query): Query<FilePageQuery>,
) -> ApiResult<Json<Page<SourceFileResponse>>> {
    app.repository(repo_id).await?;
    let files = app.ports.files.list_without_content(repo_id).await?;
    Ok(Json(Page::of(files, query.page, query.page_size)))
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/metrics", tag = "repositories",
    responses((status = 200, body = Value)))]
async fn get_metrics(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    app.repository(repo_id).await?;
    let metrics = app.ports.metrics.get(repo_id).await?;
    let metrics = metrics
        .ok_or_else(|| ApiError::not_found("metrics not computed yet — run a sync first"))?;
    Ok(Json(json!({
        "issue_metrics": metrics.issue_metrics,
        "pr_metrics": metrics.pr_metrics,
        "summary": metrics.summary,
        "computed_at": iso_format(metrics.computed_at),
    })))
}

/// Capabilities, documentation topics and open work in one call.
#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/capabilities", tag = "repositories",
    responses((status = 200, body = Value)))]
async fn capabilities(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    Ok(Json(app.repository_capabilities_by_id(repo_id).await?))
}

/// The readiness gate (MVP, READY or DONE) with each check.
#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/readiness", tag = "repositories",
    responses((status = 200, body = Value)))]
async fn readiness(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let repository = app.repository(repo_id).await?;
    Ok(Json(app.repository_readiness(repository.full_name.as_str()).await?))
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/readiness-history", tag = "repositories",
    responses((status = 200, body = Value)))]
async fn readiness_history(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let repository = app.repository(repo_id).await?;
    Ok(Json(app.readiness_history(repository.full_name.as_str()).await?))
}

// -- memories ----------------------------------------------------------------------------

/// Record a lasting note about the repository. GitHub is not changed.
#[utoipa::path(post, path = "/api/v1/repos/{repo_id}/memories", tag = "repositories",
    responses((status = 201, body = Value)))]
async fn create_memory(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(repo_id): Path<Uuid>,
    Json(body): Json<MemoryCreateRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let repository = app.repository(repo_id).await?;
    let owner = MemoryOwner::Repository(repository.full_name.as_str());
    let memory = app.remember(owner, new_memory(&body, &caller)).await?;
    Ok((StatusCode::CREATED, Json(memory)))
}

pub fn new_memory<'a>(body: &'a MemoryCreateRequest, caller: &'a CallerIdentity) -> NewMemory<'a> {
    NewMemory {
        content: &body.content,
        kind: body.kind.as_deref().unwrap_or_default(),
        author: &caller.subject,
    }
}

#[derive(Deserialize, IntoParams)]
pub struct MemoryQuery {
    /// Text to find in the content.
    query: Option<String>,
    kind: Option<String>,
    #[serde(default)]
    #[param(inline)]
    limit: Limit<50>,
}

impl MemoryQuery {
    pub fn filter(&self) -> MemoryFilter<'_> {
        MemoryFilter {
            kind: self.kind.as_deref(),
            query: self.query.as_deref(),
            limit: self.limit.get(),
        }
    }
}

/// Notes about the repository, newest first.
#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/memories", tag = "repositories",
    params(MemoryQuery), responses((status = 200, body = Value)))]
async fn list_memories(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Query(query): Query<MemoryQuery>,
) -> ApiResult<Json<Value>> {
    let repository = app.repository(repo_id).await?;
    let owner = MemoryOwner::Repository(repository.full_name.as_str());
    Ok(Json(app.recall(owner, query.filter()).await?))
}

#[utoipa::path(delete, path = "/api/v1/repos/{repo_id}/memories/{memory_id}",
    tag = "repositories", responses((status = 204)))]
async fn delete_memory(
    State(app): State<Arc<App>>,
    Path((_repo_id, memory_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    if app.forget(memory_id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found(format!("memory {memory_id} not found")))
    }
}

// -- search and answers --------------------------------------------------------------------

/// Search the documents by meaning.
#[utoipa::path(post, path = "/api/v1/repos/{repo_id}/search", tag = "repositories",
    responses((status = 200, body = Vec<SearchMatchResponse>)))]
async fn search_docs(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Json(body): Json<SearchRequest>,
) -> ApiResult<Json<Vec<SearchMatchResponse>>> {
    Ok(Json(all(app.search_documents(repo_id, &body.query, body.limit.get()).await?)))
}

/// Answer a question from the indexed content.
#[utoipa::path(post, path = "/api/v1/repos/{repo_id}/ask", tag = "repositories",
    responses((status = 200, body = AskResponse)))]
async fn ask(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(repo_id): Path<Uuid>,
    Json(body): Json<AskRequest>,
) -> ApiResult<Json<AskResponse>> {
    let answer = app.ask(repo_id, &body.question).await?;
    app.record_audit(Some(&caller), "repos.ask", Some(&repo_id.to_string())).await?;
    Ok(Json(answer.into()))
}

/// Write a description of the repository's features, in Markdown.
#[utoipa::path(post, path = "/api/v1/repos/{repo_id}/feature-document", tag = "repositories",
    responses((status = 200, body = Value)))]
async fn feature_document(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(repo_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let answer = app.ask(repo_id, FEATURE_DOCUMENT_PROMPT).await?;
    let target = repo_id.to_string();
    app.record_audit(Some(&caller), "repos.feature_document", Some(&target)).await?;
    Ok(Json(json!({
        "document": answer.answer,
        "sources": answer.sources,
        "grounded": answer.grounded,
    })))
}

/// Collect the indexed context for a task.
#[utoipa::path(post, path = "/api/v1/repos/{repo_id}/context-pack", tag = "repositories",
    responses((status = 200, body = ContextPackResponse)))]
async fn build_context_pack(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(repo_id): Path<Uuid>,
    Json(body): Json<ContextPackRequest>,
) -> ApiResult<Json<ContextPackResponse>> {
    let pack = app.context_pack(repo_id, &body.query).await?;
    app.record_audit(Some(&caller), "repos.context_pack", Some(&repo_id.to_string())).await?;
    Ok(Json(pack.into()))
}

/// Search the source code by meaning.
#[utoipa::path(post, path = "/api/v1/repos/{repo_id}/code-search", tag = "repositories",
    responses((status = 200, body = Vec<CodeChunkMatchResponse>)))]
async fn code_search(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Json(body): Json<CodeSearchRequest>,
) -> ApiResult<Json<Vec<CodeChunkMatchResponse>>> {
    Ok(Json(all(app.search_code(repo_id, &body.query, body.limit.get()).await?)))
}

// -- source code ---------------------------------------------------------------------------

#[derive(Deserialize, IntoParams)]
struct SymbolQuery {
    /// Exact name of the symbol.
    name: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/symbols", tag = "repositories",
    params(SymbolQuery), responses((status = 200, body = Value)))]
async fn list_symbols(
    State(app): State<Arc<App>>,
    Path(repo_id): Path<Uuid>,
    Query(query): Query<SymbolQuery>,
) -> ApiResult<Json<Vec<Symbol>>> {
    Ok(Json(app.symbols(repo_id, query.name.as_deref()).await?))
}

#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/files/{file_id}/content",
    tag = "repositories", responses((status = 200, body = FileContentResponse)))]
async fn file_content(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path((repo_id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    Ok(Json(app.file_content(repo_id, file_id, Some(&caller)).await?))
}

/// Files this file imports, and files that import it.
#[utoipa::path(get, path = "/api/v1/repos/{repo_id}/files/{file_id}/related",
    tag = "repositories", responses((status = 200, body = Value)))]
async fn related_files(
    State(app): State<Arc<App>>,
    Path((repo_id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    Ok(Json(app.related_files(repo_id, file_id).await?))
}
