//! The REST API.

mod access;
mod api_keys;
mod error;
mod extract;
mod github;
mod health;
mod intelligence;
mod models;
mod openapi;
mod rate_limit;
mod repositories;
mod webhooks;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::FromRef;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use mnemosyne_core::App;
use mnemosyne_core::ports::Authenticator;
use tower_http::cors::{AllowOrigin, CorsLayer};
use utoipa_axum::router::OpenApiRouter;

pub use health::{Component, Probe};

use crate::config::Settings;
use error::ApiError;
pub(crate) use rate_limit::{Bucket, RateLimiter};

const CORS_MAX_AGE: Duration = Duration::from_secs(3600);

type Routes = OpenApiRouter<ApiState>;

/// What the handlers share.
#[derive(Clone)]
struct ApiState {
    app: Arc<App>,
    authenticator: Arc<dyn Authenticator>,
    components: Arc<[Component]>,
    settings: Arc<Settings>,
    limiter: Arc<RateLimiter>,
}

impl FromRef<ApiState> for Arc<App> {
    fn from_ref(api: &ApiState) -> Self {
        api.app.clone()
    }
}

impl FromRef<ApiState> for Arc<Settings> {
    fn from_ref(api: &ApiState) -> Self {
        api.settings.clone()
    }
}

/// The API with its OpenAPI document at `/openapi.json`.
///
/// Serve it with connect info, which rate limiting needs without a trusted proxy.
pub fn router(
    app: Arc<App>,
    authenticator: Arc<dyn Authenticator>,
    components: Vec<Component>,
    settings: Arc<Settings>,
) -> Router {
    let api = ApiState {
        app,
        authenticator,
        components: components.into(),
        limiter: Arc::new(RateLimiter::new(settings.rest.rate_limits.clone())),
        settings,
    };
    let (routes, document) = OpenApiRouter::new()
        .merge(health::routes(&api))
        .merge(github::routes(&api))
        .merge(repositories::routes(&api))
        .merge(intelligence::routes(&api))
        .merge(webhooks::routes(&api))
        .merge(api_keys::routes(&api))
        .split_for_parts();
    let document = openapi::complete(document).to_json().expect("the document is plain data");
    let document = Bytes::from(document);
    let describe = || async { ([(header::CONTENT_TYPE, "application/json")], document) };
    let documentation: Router<ApiState> =
        access::public(&api, Bucket::Default, Routes::new().route("/openapi.json", get(describe)))
            .into();
    routes
        .merge(documentation)
        .fallback(|| async { ApiError::not_found("no such endpoint") })
        .method_not_allowed_fallback(method_not_allowed)
        .layer(cors(&api.settings.rest.cors_allowed_origins))
        .with_state(api)
}

async fn method_not_allowed() -> impl IntoResponse {
    let status = StatusCode::METHOD_NOT_ALLOWED;
    ApiError::new(status, "method_not_allowed", "this endpoint does not support the method")
}

fn cors(origins: &[String]) -> CorsLayer {
    let origins = if origins.iter().any(|origin| origin == "*") {
        AllowOrigin::any()
    } else {
        AllowOrigin::list(origins.iter().filter_map(|origin| HeaderValue::from_str(origin).ok()))
    };
    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE, Method::OPTIONS])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
        .max_age(CORS_MAX_AGE)
}
