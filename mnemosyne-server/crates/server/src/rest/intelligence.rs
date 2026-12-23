//! Engineering metrics of repositories, organizations and the whole portfolio.

use std::sync::Arc;

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use mnemosyne_core::App;
use mnemosyne_core::app::{MemoryOwner, SearchKind};
use mnemosyne_core::domain::identity::CallerIdentity;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::IntoParams;
use utoipa_axum::routes;
use uuid::Uuid;

use super::access::{Access, restricted};
use super::error::ApiResult;
use super::extract::{Json, Path, Query, from_text};
use super::models::{CompareRequest, Limit, MemoryCreateRequest};
use super::rate_limit::Bucket;
use super::repositories::{MemoryQuery, new_memory};
use super::{ApiState, Routes};

pub fn routes(api: &ApiState) -> Routes {
    let reads = repository_reports().merge(organization_reports()).merge(portfolio_reports());
    let search = Routes::new().routes(routes!(search));
    let changes = Routes::new().routes(routes!(create_organization_memory));
    restricted(api, Access::Entitled, Bucket::Default, reads)
        .merge(restricted(api, Access::Entitled, Bucket::Llm, search))
        .merge(restricted(api, Access::Writer, Bucket::Default, changes))
}

fn repository_reports() -> Routes {
    Routes::new()
        .routes(routes!(health))
        .routes(routes!(delivery))
        .routes(routes!(backlog))
        .routes(routes!(review_bottlenecks))
        .routes(routes!(maintenance_risk))
        .routes(routes!(onboarding))
        .routes(routes!(flow))
        .routes(routes!(throughput))
        .routes(routes!(forecast))
        .routes(routes!(work_mix))
        .routes(routes!(quality))
        .routes(routes!(milestones))
        .routes(routes!(team_load))
}

fn organization_reports() -> Routes {
    Routes::new()
        .routes(routes!(organization_intelligence))
        .routes(routes!(organization_capabilities))
        .routes(routes!(organization_openspec_coverage))
        .routes(routes!(organization_readiness))
        .routes(routes!(organization_readiness_regressions))
        .routes(routes!(organization_digest))
        .routes(routes!(organization_vulnerabilities))
        .routes(routes!(list_organization_memories))
}

fn portfolio_reports() -> Routes {
    Routes::new()
        .routes(routes!(portfolio))
        .routes(routes!(compare))
        .routes(routes!(delivery_scorecard))
        .routes(routes!(stale_issues))
        .routes(routes!(stale_prs))
        .routes(routes!(recent_activity))
}

/// Reports are described in `docs/engineering-intelligence.md`, not in the OpenAPI document.
type Report = ApiResult<Json<Value>>;

fn report(content: impl Serialize) -> Report {
    Ok(Json(serde_json::to_value(content).map_err(anyhow::Error::from)?))
}

// -- one repository ----------------------------------------------------------------------

/// Health score, grade and findings.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/health",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn health(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.repository_health(repo_id).await?)
}

/// How fast pull requests are merged.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/delivery",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn delivery(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.delivery_metrics(repo_id).await?)
}

/// Open issues and their age.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/backlog",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn backlog(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.backlog_metrics(repo_id).await?)
}

/// Pull requests waiting for review.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/review-bottlenecks",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn review_bottlenecks(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.review_bottlenecks(repo_id).await?)
}

/// Risk of the repository becoming unmaintained, with reasons.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/maintenance-risk",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn maintenance_risk(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.maintenance_risk(repo_id).await?)
}

/// What a newcomer should know.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/onboarding",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn onboarding(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.onboarding_summary(repo_id).await?)
}

/// Cycle times, work in progress and ageing.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/flow",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn flow(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.delivery_flow(repo_id).await?)
}

/// Closed and open issues over time.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/throughput",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn throughput(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.throughput_trend(repo_id).await?)
}

/// When the backlog would be cleared at the current rate.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/forecast",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn forecast(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.backlog_forecast(repo_id).await?)
}

/// Shares of features, bugs, debt and documentation.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/work-mix",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn work_mix(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.work_mix(repo_id).await?)
}

/// Bug ratio, reopened issues and time to first response.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/quality",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn quality(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.quality_signals(repo_id).await?)
}

/// Work per person and bus factor.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/team-load",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn team_load(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(app.team_load(repo_id).await?)
}

/// Progress of each milestone, and whether it is at risk.
#[utoipa::path(get, path = "/api/v1/intelligence/repositories/{repo_id}/milestones",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn milestones(State(app): State<Arc<App>>, Path(repo_id): Path<Uuid>) -> Report {
    report(json!({ "milestones": app.milestone_progress(repo_id).await? }))
}

// -- one organization --------------------------------------------------------------------

/// Health and delivery of the organization.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/intelligence",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn organization_intelligence(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
) -> Report {
    report(app.organization_intelligence(&organization).await?)
}

/// What the organization can do now: all capabilities, and a brief per project.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/capabilities",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn organization_capabilities(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
) -> Report {
    report(app.organization_capabilities(&organization).await?)
}

/// Which repositories use OpenSpec.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/openspec-coverage",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn organization_openspec_coverage(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
) -> Report {
    report(app.organization_openspec_coverage(&organization).await?)
}

/// Readiness gate of each repository, and their distribution.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/readiness",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn organization_readiness(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
) -> Report {
    report(app.organization_readiness(&organization).await?)
}

/// Repositories whose readiness gate dropped.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/readiness-regressions",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn organization_readiness_regressions(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
) -> Report {
    report(app.organization_regressions(&organization).await?)
}

/// What needs attention: regressions, stale work and milestones at risk.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/digest",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn organization_digest(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
) -> Report {
    report(app.digest(&organization).await?)
}

/// Repositories with open critical or high alerts, most critical first.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/vulnerabilities",
    tag = "intelligence", responses((status = 200, body = Value)))]
async fn organization_vulnerabilities(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
) -> Report {
    report(app.organization_vulnerabilities(&organization).await?)
}

/// Record a lasting note about the organization.
#[utoipa::path(post, path = "/api/v1/intelligence/organizations/{organization}/memories",
    tag = "intelligence", responses((status = 201, body = Value)))]
async fn create_organization_memory(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(organization): Path<String>,
    Json(body): Json<MemoryCreateRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let owner = MemoryOwner::Organization(&organization);
    let memory = app.remember(owner, new_memory(&body, &caller)).await?;
    Ok((StatusCode::CREATED, Json(memory)))
}

/// Notes about the organization, newest first.
#[utoipa::path(get, path = "/api/v1/intelligence/organizations/{organization}/memories",
    tag = "intelligence", params(MemoryQuery), responses((status = 200, body = Value)))]
async fn list_organization_memories(
    State(app): State<Arc<App>>,
    Path(organization): Path<String>,
    Query(query): Query<MemoryQuery>,
) -> Report {
    report(app.recall(MemoryOwner::Organization(&organization), query.filter()).await?)
}

// -- all accessible repositories ------------------------------------------------------------

#[derive(Deserialize, IntoParams)]
struct OrganizationQuery {
    organization: Option<String>,
}

/// Health of every repository.
#[utoipa::path(get, path = "/api/v1/intelligence/portfolio", tag = "intelligence",
    params(OrganizationQuery), responses((status = 200, body = Value)))]
async fn portfolio(State(app): State<Arc<App>>, Query(query): Query<OrganizationQuery>) -> Report {
    report(app.portfolio(query.organization.as_deref()).await?)
}

/// Key figures of several repositories side by side.
#[utoipa::path(post, path = "/api/v1/intelligence/compare", tag = "intelligence",
    responses((status = 200, body = Value)))]
async fn compare(State(app): State<Arc<App>>, Json(body): Json<CompareRequest>) -> Report {
    report(json!({ "comparison": app.compare_repositories(&body.repository_ids).await? }))
}

/// Delivery figures of every repository.
#[utoipa::path(get, path = "/api/v1/intelligence/delivery-scorecard", tag = "intelligence",
    params(OrganizationQuery), responses((status = 200, body = Value)))]
async fn delivery_scorecard(
    State(app): State<Arc<App>>,
    Query(query): Query<OrganizationQuery>,
) -> Report {
    let scorecard = app.delivery_scorecard(query.organization.as_deref()).await?;
    report(json!({ "scorecard": scorecard }))
}

const fn search_kind() -> SearchKind {
    SearchKind::Documents
}

#[derive(Deserialize, IntoParams)]
struct SearchQuery {
    query: String,
    #[serde(default = "search_kind", deserialize_with = "from_text")]
    #[param(value_type = String, required = false, pattern = "^(docs|code|issues)$",
        default = "docs")]
    kind: SearchKind,
    organization: Option<String>,
    #[serde(default)]
    #[param(inline)]
    limit: Limit<8>,
}

/// Search every accessible repository.
#[utoipa::path(get, path = "/api/v1/intelligence/search", tag = "intelligence",
    params(SearchQuery), responses((status = 200, body = Value)))]
async fn search(State(app): State<Arc<App>>, Query(query): Query<SearchQuery>) -> Report {
    let organization = query.organization.as_deref();
    let limit = query.limit.size();
    let results = app.search_everywhere(&query.query, query.kind, organization, limit).await?;
    report(json!({ "results": results }))
}

const fn stale_days() -> i64 {
    30
}

#[derive(Deserialize, IntoParams)]
struct StaleQuery {
    organization: Option<String>,
    /// Days without activity.
    #[serde(default = "stale_days")]
    #[param(default = 30)]
    threshold_days: i64,
    #[serde(default)]
    #[param(inline)]
    limit: Limit<50>,
}

/// Open issues without recent activity, oldest first.
#[utoipa::path(get, path = "/api/v1/intelligence/stale-issues", tag = "intelligence",
    params(StaleQuery), responses((status = 200, body = Value)))]
async fn stale_issues(State(app): State<Arc<App>>, Query(query): Query<StaleQuery>) -> Report {
    let StaleQuery { organization, threshold_days, limit } = query;
    let stale =
        app.find_stale_issues(organization.as_deref(), threshold_days, limit.size()).await?;
    report(json!({ "stale": stale }))
}

/// Open pull requests without recent activity, oldest first.
#[utoipa::path(get, path = "/api/v1/intelligence/stale-prs", tag = "intelligence",
    params(StaleQuery), responses((status = 200, body = Value)))]
async fn stale_prs(State(app): State<Arc<App>>, Query(query): Query<StaleQuery>) -> Report {
    let StaleQuery { organization, threshold_days, limit } = query;
    let stale =
        app.find_stale_pull_requests(organization.as_deref(), threshold_days, limit.size()).await?;
    report(json!({ "stale": stale }))
}

#[derive(Deserialize, IntoParams)]
struct ActivityQuery {
    organization: Option<String>,
    #[serde(default)]
    #[param(inline)]
    limit: Limit<15>,
}

/// Latest syncs, issues and pull requests.
#[utoipa::path(get, path = "/api/v1/intelligence/recent-activity", tag = "intelligence",
    params(ActivityQuery), responses((status = 200, body = Value)))]
async fn recent_activity(
    State(app): State<Arc<App>>,
    Query(query): Query<ActivityQuery>,
) -> Report {
    report(app.recent_activity(query.organization.as_deref(), query.limit.size()).await?)
}
