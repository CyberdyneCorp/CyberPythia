use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::State;
use futures_util::future::join_all;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::routes;

use super::access::{Access, public, restricted};
use super::extract::Json;
use super::rate_limit::Bucket;
use super::{ApiState, Routes};

const TIMEOUT: Duration = Duration::from_secs(5);

/// Checks that a service this server depends on is usable.
#[async_trait]
pub trait Probe: Send + Sync {
    async fn check(&self) -> anyhow::Result<()>;
}

#[derive(Clone)]
pub struct Component {
    pub name: &'static str,
    pub probe: Arc<dyn Probe>,
}

pub fn routes(api: &ApiState) -> Routes {
    let details = Routes::new().routes(routes!(admin_health));
    public(api, Bucket::Health, Routes::new().routes(routes!(health))).merge(restricted(
        api,
        Access::Admin,
        Bucket::Default,
        details,
    ))
}

#[derive(Serialize, ToSchema)]
struct HealthResponse {
    /// `ok` or `degraded`.
    status: &'static str,
}

#[derive(Serialize, ToSchema)]
struct ComponentHealthResponse {
    status: &'static str,
    /// `ok` or `error` per component.
    checks: BTreeMap<&'static str, &'static str>,
}

/// Overall status. Answers 200 while serving, and names no component.
#[utoipa::path(get, path = "/api/v1/health", tag = "health",
    responses((status = 200, body = HealthResponse)))]
async fn health(State(api): State<ApiState>) -> Json<HealthResponse> {
    Json(HealthResponse { status: overall(&check_all(&api.components).await) })
}

/// Status of each component.
#[utoipa::path(get, path = "/api/v1/admin/health", tag = "admin",
    responses((status = 200, body = ComponentHealthResponse)))]
async fn admin_health(State(api): State<ApiState>) -> Json<ComponentHealthResponse> {
    let checks = check_all(&api.components).await;
    Json(ComponentHealthResponse { status: overall(&checks), checks })
}

async fn check_all(components: &[Component]) -> BTreeMap<&'static str, &'static str> {
    let checks = components.iter().map(async |component| {
        let result = tokio::time::timeout(TIMEOUT, component.probe.check()).await;
        let failure = match result {
            Ok(Ok(())) => return (component.name, "ok"),
            Ok(Err(error)) => format!("{error:#}"),
            Err(_) => "timed out".to_owned(),
        };
        tracing::warn!(component = component.name, failure, "health check failed");
        (component.name, "error")
    });
    join_all(checks).await.into_iter().collect()
}

fn overall(checks: &BTreeMap<&str, &str>) -> &'static str {
    if checks.values().all(|status| *status == "ok") { "ok" } else { "degraded" }
}
