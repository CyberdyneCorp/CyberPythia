//! GitHub connections, organizations and sync history. For administrators.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Redirect;
use mnemosyne_core::app::AppManifest;
use mnemosyne_core::domain::entities::{Organization, Repository};
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::domain::text::truncate_chars;
use mnemosyne_core::{App, AppError};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::IntoParams;
use utoipa_axum::routes;
use uuid::Uuid;

use super::access::{Access, public, restricted};
use super::error::{ApiError, ApiResult};
use super::extract::{Json, Path, Query};
use super::models::{
    AppConnectRequest, ConnectRequest, ConnectionDeleteResponse, ConnectionResponse,
    ConnectionTestResponse, OrganizationResponse, OrganizationUpdateRequest, RepositoryResponse,
    SyncJobSummaryResponse, SyncRunResponse, WebhookDeliveryResponse, all,
};
use super::rate_limit::Bucket;
use super::{ApiState, Routes};
use crate::config::Settings;

const MAX_ERROR_CHARS: usize = 200;
const QUERY_VALUE: &AsciiSet =
    &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

pub fn routes(api: &ApiState) -> Routes {
    // GitHub sends the browser here. The signed state ties the request to an administrator.
    let callbacks = Routes::new().routes(routes!(app_manifest_callback)).routes(routes!(app_setup));
    let administration = Routes::new()
        .routes(routes!(connect))
        .routes(routes!(connect_app))
        .routes(routes!(discover_app_repositories))
        .routes(routes!(app_manifest))
        .routes(routes!(list_connections))
        .routes(routes!(test_connection))
        .routes(routes!(delete_connection))
        .routes(routes!(list_organizations))
        .routes(routes!(set_organization_sync))
        .routes(routes!(webhook_deliveries))
        .routes(routes!(sync_runs))
        .routes(routes!(sync_jobs));
    public(api, Bucket::Default, callbacks).merge(restricted(
        api,
        Access::Admin,
        Bucket::Default,
        administration,
    ))
}

/// Connect with an access token.
#[utoipa::path(post, path = "/api/v1/github/connect", tag = "github",
    responses((status = 201, body = ConnectionResponse)))]
async fn connect(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Json(body): Json<ConnectRequest>,
) -> ApiResult<(StatusCode, Json<ConnectionResponse>)> {
    let view = app.connect_token(&body.token).await?;
    app.record_audit(Some(&caller), "github.connect", Some(&view.owner)).await?;
    Ok((StatusCode::CREATED, Json(view.into())))
}

/// Connect with the installation of an existing GitHub App.
#[utoipa::path(post, path = "/api/v1/github/app/connect", tag = "github",
    responses((status = 201, body = ConnectionResponse)))]
async fn connect_app(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Json(body): Json<AppConnectRequest>,
) -> ApiResult<(StatusCode, Json<ConnectionResponse>)> {
    let AppConnectRequest { app_id, installation_id, private_key, webhook_secret } = body;
    let view = app.connect_app(&app_id, &installation_id, &private_key, &webhook_secret).await?;
    app.record_audit(Some(&caller), "github.app_connect", Some(&view.owner)).await?;
    Ok((StatusCode::CREATED, Json(view.into())))
}

#[utoipa::path(post, path = "/api/v1/github/app/installations/{connection_id}/repos",
    tag = "github", responses((status = 200, body = Vec<RepositoryResponse>)))]
async fn discover_app_repositories(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(connection_id): Path<Uuid>,
) -> ApiResult<Json<Vec<RepositoryResponse>>> {
    let repositories = app.discover(connection_id).await?;
    let target = connection_id.to_string();
    app.record_audit(Some(&caller), "github.app_discover", Some(&target)).await?;
    Ok(Json(all(repositories)))
}

#[derive(Deserialize, IntoParams)]
struct ManifestQuery {
    organization: String,
}

/// What the browser posts to GitHub to create an App.
#[utoipa::path(get, path = "/api/v1/github/app/manifest", tag = "github",
    params(ManifestQuery), responses((status = 200, body = Value)))]
async fn app_manifest(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Query(query): Query<ManifestQuery>,
) -> Json<Value> {
    let AppManifest { manifest, post_url, state } =
        app.app_manifest(&query.organization, &caller.subject);
    Json(json!({ "manifest": manifest, "post_url": post_url, "state": state }))
}

#[derive(Deserialize, IntoParams)]
struct ManifestCallbackQuery {
    code: String,
    state: String,
}

/// Where GitHub returns after creating the App. Continues with its installation.
#[utoipa::path(get, path = "/api/v1/github/app/manifest-callback", tag = "github",
    params(ManifestCallbackQuery), responses((status = 303, description = "Next step")))]
async fn app_manifest_callback(
    State(app): State<Arc<App>>,
    State(settings): State<Arc<Settings>>,
    Query(query): Query<ManifestCallbackQuery>,
) -> ApiResult<Redirect> {
    match app.complete_manifest(&query.code, &query.state).await {
        Ok((_, install_url)) => Ok(Redirect::to(&install_url)),
        Err(error) => show_error(&settings, error),
    }
}

#[derive(Deserialize, IntoParams)]
struct SetupQuery {
    installation_id: String,
    state: String,
    #[param(value_type = String, required = false, default = "install")]
    #[expect(dead_code, reason = "sent by GitHub, not needed")]
    setup_action: Option<String>,
}

/// Where GitHub returns after the App was installed. Continues in the web app.
#[utoipa::path(get, path = "/api/v1/github/app/setup", tag = "github",
    params(SetupQuery), responses((status = 303, description = "The web app")))]
async fn app_setup(
    State(app): State<Arc<App>>,
    State(settings): State<Arc<Settings>>,
    Query(query): Query<SetupQuery>,
) -> ApiResult<Redirect> {
    match app.complete_setup(&query.installation_id, &query.state).await {
        Ok(_) => Ok(connections_page(&settings, "app_connected=1")),
        Err(error) => show_error(&settings, error),
    }
}

fn show_error(settings: &Settings, error: AppError) -> ApiResult<Redirect> {
    if !error.is_refusal() {
        return Err(error.into());
    }
    let message = error.to_string();
    let message = utf8_percent_encode(truncate_chars(&message, MAX_ERROR_CHARS), QUERY_VALUE);
    Ok(connections_page(settings, &format!("app_error={message}")))
}

fn connections_page(settings: &Settings, query: &str) -> Redirect {
    let web = settings.rest.public_web_base_url.trim_end_matches('/');
    Redirect::to(&format!("{web}/connections?{query}"))
}

#[utoipa::path(get, path = "/api/v1/github/connections", tag = "github",
    responses((status = 200, body = Vec<ConnectionResponse>)))]
async fn list_connections(State(app): State<Arc<App>>) -> ApiResult<Json<Vec<ConnectionResponse>>> {
    Ok(Json(all(app.list_connections().await?)))
}

/// Check that GitHub accepts the credential.
#[utoipa::path(post, path = "/api/v1/github/connections/{connection_id}/test", tag = "github",
    responses((status = 200, body = ConnectionTestResponse)))]
async fn test_connection(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(connection_id): Path<Uuid>,
) -> ApiResult<Json<ConnectionTestResponse>> {
    let health = app.test_connection(connection_id).await?;
    let target = connection_id.to_string();
    app.record_audit(Some(&caller), "github.test", Some(&target)).await?;
    Ok(Json(health.into()))
}

/// Delete a connection and everything indexed through it, in the background.
#[utoipa::path(delete, path = "/api/v1/github/connections/{connection_id}", tag = "github",
    responses((status = 202, body = ConnectionDeleteResponse)))]
async fn delete_connection(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(connection_id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<ConnectionDeleteResponse>)> {
    let repository_count = app.begin_delete_connection(connection_id).await?;
    let target = connection_id.to_string();
    app.record_audit(Some(&caller), "github.disconnect", Some(&target)).await?;
    Ok((StatusCode::ACCEPTED, Json(ConnectionDeleteResponse { repository_count })))
}

#[utoipa::path(get, path = "/api/v1/github/organizations", tag = "github",
    responses((status = 200, body = Vec<OrganizationResponse>)))]
async fn list_organizations(
    State(app): State<Arc<App>>,
) -> ApiResult<Json<Vec<OrganizationResponse>>> {
    let organizations = app.ports.organizations.list_all().await?;
    let repositories = app.ports.repositories.list_all(false).await?;
    let mut by_owner: HashMap<&str, Vec<&Repository>> = HashMap::new();
    for repository in &repositories {
        by_owner.entry(repository.full_name.owner()).or_default().push(repository);
    }
    let with_counts = |organization: Organization| {
        let owned = by_owner.get(organization.login.as_str()).map_or(&[][..], Vec::as_slice);
        organization_response(organization, owned)
    };
    Ok(Json(organizations.into_iter().map(with_counts).collect()))
}

/// Include an organization in the daily sync, or leave it out.
#[utoipa::path(patch, path = "/api/v1/github/organizations/{login}", tag = "github",
    responses((status = 200, body = OrganizationResponse)))]
async fn set_organization_sync(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(login): Path<String>,
    Json(body): Json<OrganizationUpdateRequest>,
) -> ApiResult<Json<OrganizationResponse>> {
    let organization = app
        .ports
        .organizations
        .set_enabled(&login, body.sync_enabled)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("organization '{login}' not found")))?;
    let target = format!("{login}:sync_enabled={}", body.sync_enabled);
    app.record_audit(Some(&caller), "github.org_sync", Some(&target)).await?;
    let repositories = app.ports.repositories.list_all(false).await?;
    let owned: Vec<_> = repositories.iter().filter(|r| r.full_name.owner() == login).collect();
    Ok(Json(organization_response(organization, &owned)))
}

fn organization_response(
    organization: Organization,
    owned: &[&Repository],
) -> OrganizationResponse {
    OrganizationResponse {
        login: organization.login,
        sync_enabled: organization.sync_enabled,
        total_repos: owned.len(),
        enabled_repos: owned.iter().filter(|repository| repository.enabled).count(),
    }
}

#[utoipa::path(get, path = "/api/v1/admin/webhook-deliveries", tag = "admin",
    responses((status = 200, body = Vec<WebhookDeliveryResponse>)))]
async fn webhook_deliveries(
    State(app): State<Arc<App>>,
) -> ApiResult<Json<Vec<WebhookDeliveryResponse>>> {
    Ok(Json(all(app.ports.webhook_deliveries.list_recent(100).await?)))
}

/// Recent daily runs.
#[utoipa::path(get, path = "/api/v1/admin/sync-runs", tag = "admin",
    responses((status = 200, body = Vec<SyncRunResponse>)))]
async fn sync_runs(State(app): State<Arc<App>>) -> ApiResult<Json<Vec<SyncRunResponse>>> {
    Ok(Json(all(app.ports.sync_runs.list_recent(50).await?)))
}

/// Recent syncs of single repositories.
#[utoipa::path(get, path = "/api/v1/admin/sync-jobs", tag = "admin",
    responses((status = 200, body = Vec<SyncJobSummaryResponse>)))]
async fn sync_jobs(State(app): State<Arc<App>>) -> ApiResult<Json<Vec<SyncJobSummaryResponse>>> {
    let jobs = app.ports.sync_jobs.list_recent(50).await?;
    let repositories = app.ports.repositories.list_all(false).await?;
    let names: HashMap<Uuid, String> =
        repositories.into_iter().map(|r| (r.id, r.full_name.into())).collect();
    let summaries = jobs.into_iter().map(|job| {
        let name = names.get(&job.repository_id).cloned();
        SyncJobSummaryResponse::new(job, name)
    });
    Ok(Json(summaries.collect()))
}
