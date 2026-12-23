use std::sync::Arc;

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use mnemosyne_core::App;
use mnemosyne_core::app::NewApiKey;
use mnemosyne_core::domain::identity::CallerIdentity;
use utoipa_axum::routes;
use uuid::Uuid;

use super::access::{Access, restricted};
use super::error::{ApiError, ApiResult};
use super::extract::{Json, List, Path};
use super::models::{ApiKeyCreateRequest, ApiKeyCreatedResponse, ApiKeyResponse, all};
use super::rate_limit::Bucket;
use super::{ApiState, Routes};

pub fn routes(api: &ApiState) -> Routes {
    let routes = Routes::new()
        .routes(routes!(list_api_keys, create_api_key))
        .routes(routes!(revoke_api_key))
        .routes(routes!(delete_api_key));
    restricted(api, Access::Admin, Bucket::Default, routes)
}

#[utoipa::path(post, path = "/api/v1/api-keys", tag = "api-keys",
    responses((status = 201, body = ApiKeyCreatedResponse)))]
async fn create_api_key(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Json(body): Json<ApiKeyCreateRequest>,
) -> ApiResult<(StatusCode, Json<ApiKeyCreatedResponse>)> {
    let new = NewApiKey {
        label: body.label.to_string(),
        created_by: caller.subject.clone(),
        expires_in_days: body.expires_in_days.map(|days| days.get()),
        allowed_organizations: body.allowed_organizations.map(List::into_inner).unwrap_or_default(),
    };
    let created = app.create_api_key(new).await?;
    let target = created.key.id.to_string();
    app.record_audit(Some(&caller), "apikey.create", Some(&target)).await?;
    let body = ApiKeyCreatedResponse { key: created.plaintext, metadata: created.key.into() };
    Ok((StatusCode::CREATED, Json(body)))
}

#[utoipa::path(get, path = "/api/v1/api-keys", tag = "api-keys",
    responses((status = 200, body = Vec<ApiKeyResponse>)))]
async fn list_api_keys(State(app): State<Arc<App>>) -> ApiResult<Json<Vec<ApiKeyResponse>>> {
    Ok(Json(all(app.ports.api_keys.list_all().await?)))
}

/// Invalidate a key and keep its record.
#[utoipa::path(post, path = "/api/v1/api-keys/{key_id}/revoke", tag = "api-keys",
    responses((status = 204)))]
async fn revoke_api_key(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(key_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let found = app.ports.api_keys.revoke(key_id).await?;
    changed(&app, &caller, "apikey.revoke", key_id, found).await
}

/// Remove a key permanently.
#[utoipa::path(delete, path = "/api/v1/api-keys/{key_id}", tag = "api-keys",
    responses((status = 204)))]
async fn delete_api_key(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<CallerIdentity>,
    Path(key_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let found = app.ports.api_keys.delete(key_id).await?;
    changed(&app, &caller, "apikey.delete", key_id, found).await
}

async fn changed(
    app: &App,
    caller: &CallerIdentity,
    operation: &str,
    key_id: Uuid,
    found: bool,
) -> ApiResult<StatusCode> {
    if !found {
        return Err(ApiError::not_found(format!("api key '{key_id}' not found")));
    }
    app.record_audit(Some(caller), operation, Some(&key_id.to_string())).await?;
    Ok(StatusCode::NO_CONTENT)
}
