//! Who may call a route, how often, and which organizations they see.

use std::sync::Arc;

use axum::extract::{MatchedPath, Request, State};
use axum::http::request::Parts;
use axum::middleware::{Next, from_fn_with_state};
use axum::response::Response;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::domain::org_scope::with_scope;
use mnemosyne_core::ports::AuthError;
use utoipa::openapi::security::SecurityRequirement;
use utoipa_axum::router::OpenApiRouter;

use super::error::{ApiError, ApiResult};
use super::openapi::{BEARER, operations};
use super::rate_limit::Bucket;
use super::{ApiState, Routes};
use crate::auth::bearer_token;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Holds the entitlement for this product.
    Entitled,
    /// Entitled, and not a read-only credential such as an API key.
    Writer,
    Admin,
}

struct Guard {
    api: ApiState,
    access: Access,
    bucket: Bucket,
}

/// Require a bearer credential with this access on every route of `routes`.
///
/// Handlers get the caller as `Extension<CallerIdentity>`, and run in the caller's
/// organization scope.
pub fn restricted(api: &ApiState, access: Access, bucket: Bucket, mut routes: Routes) -> Routes {
    for operation in operations(routes.get_openapi_mut()) {
        operation.security = Some(vec![SecurityRequirement::new::<_, _, String>(BEARER, [])]);
    }
    let guard = Arc::new(Guard { api: api.clone(), access, bucket });
    routes.route_layer(from_fn_with_state(guard, admit_caller))
}

/// Routes anyone may call, limited by client address.
pub fn public(api: &ApiState, bucket: Bucket, routes: Routes) -> OpenApiRouter<ApiState> {
    routes.route_layer(from_fn_with_state((api.clone(), bucket), admit_anyone))
}

async fn admit_anyone(
    State((api, bucket)): State<(ApiState, Bucket)>,
    request: Request,
    next: Next,
) -> ApiResult<Response> {
    let (parts, body) = request.into_parts();
    let address = api.limiter.client_address(&parts);
    api.limiter.count(bucket, &address, parts.uri.path())?;
    Ok(next.run(Request::from_parts(parts, body)).await)
}

async fn admit_caller(
    State(guard): State<Arc<Guard>>,
    request: Request,
    next: Next,
) -> ApiResult<Response> {
    let (mut parts, body) = request.into_parts();
    let caller = guard.identify(&parts).await?;
    guard.authorize(&caller, &parts).await?;
    let scope = caller.allowed_organizations(&guard.api.settings.auth.required_entitlement);
    parts.extensions.insert(caller);
    Ok(with_scope(scope, next.run(Request::from_parts(parts, body))).await)
}

impl Guard {
    /// Validate the credential.
    ///
    /// Accepted requests count for the caller, refused ones for the client address, so that
    /// made-up credentials do not get limits of their own.
    async fn identify(&self, request: &Parts) -> ApiResult<CallerIdentity> {
        let limiter = &self.api.limiter;
        let path = self.counted_path(request);
        let address = limiter.client_address(request);
        limiter.check_open(self.bucket, &address, path)?;
        match self.verify(request, &address).await {
            Ok(caller) => {
                limiter.count(self.bucket, &format!("auth:{}", caller.subject), path)?;
                Ok(caller)
            }
            Err(error) => {
                limiter.count(self.bucket, &address, path)?;
                Err(error)
            }
        }
    }

    /// Calls of a language model cost money, so they count together for all repositories.
    fn counted_path<'a>(&self, request: &'a Parts) -> &'a str {
        let route = request.extensions.get::<MatchedPath>();
        match route.filter(|_| self.bucket == Bucket::Llm) {
            Some(route) => route.as_str(),
            None => request.uri.path(),
        }
    }

    async fn verify(&self, request: &Parts, address: &str) -> ApiResult<CallerIdentity> {
        let token = bearer_token(&request.headers)
            .ok_or_else(|| ApiError::unauthenticated("missing bearer token"))?;
        // Administrators are checked with the identity provider, so that a revoked token
        // that has not expired cannot administer.
        let introspect = self.access == Access::Admin && self.api.settings.auth.introspect_admin;
        match self.api.authenticator.verify(token, introspect).await {
            Ok(caller) => Ok(caller),
            Err(AuthError::InvalidToken(_)) => {
                if self.api.limiter.may_record_refusal(address) {
                    self.record_denied(None, "auth", request).await?;
                }
                Err(ApiError::unauthenticated("invalid token"))
            }
            Err(AuthError::Unavailable(reason)) => {
                tracing::error!(reason, "cannot validate a credential");
                Err(ApiError::unavailable("authentication service unavailable"))
            }
        }
    }

    async fn authorize(&self, caller: &CallerIdentity, request: &Parts) -> ApiResult<()> {
        let auth = &self.api.settings.auth;
        let entitlement = &auth.required_entitlement;
        let (operation, error) = if !caller.can_access(entitlement, &auth.service_audience) {
            let message = format!("missing required entitlement '{entitlement}'");
            ("access", ApiError::forbidden("missing_entitlement", message))
        } else if self.access == Access::Writer && caller.is_read_only {
            let message = "read-only credentials cannot modify data";
            ("write", ApiError::forbidden("read_only", message))
        } else if self.access == Access::Admin && !caller.can_administer(&auth.admin_scope) {
            let message = "administrator privileges required";
            ("admin", ApiError::forbidden("admin_required", message))
        } else {
            return Ok(());
        };
        self.record_denied(Some(caller), operation, request).await?;
        Err(error)
    }

    async fn record_denied(
        &self,
        caller: Option<&CallerIdentity>,
        operation: &str,
        request: &Parts,
    ) -> ApiResult<()> {
        let operation = format!("{operation}.{} {}", request.method, request.uri.path());
        Ok(self.api.app.record_denied(caller, &operation, None).await?)
    }
}
