//! Decides who may call tools.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use mnemosyne_core::App;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{AuthError, Authenticator};
use serde_json::json;

use crate::auth::bearer_token;
use crate::config;

pub struct Access {
    app: Arc<App>,
    authenticator: Arc<dyn Authenticator>,
    entitlement: String,
    audience: String,
}

/// Why a caller is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
enum Unauthenticated {
    #[error("unauthenticated: missing bearer token")]
    MissingToken,
    #[error("unauthenticated: invalid token")]
    InvalidToken,
    #[error("auth_unavailable: authentication service unreachable")]
    Unavailable,
}

impl Access {
    pub fn new(
        app: Arc<App>,
        authenticator: Arc<dyn Authenticator>,
        settings: &config::Auth,
    ) -> Self {
        Self {
            app,
            authenticator,
            entitlement: settings.required_entitlement.clone(),
            audience: settings.service_audience.clone(),
        }
    }

    /// The caller of a tool, or why the call is refused.
    pub async fn admit(
        &self,
        request: Option<&Parts>,
        writes: bool,
    ) -> Result<CallerIdentity, String> {
        let caller = self.caller(request).await.map_err(|refusal| refusal.to_string())?;
        if !caller.can_access(&self.entitlement, &self.audience) {
            self.record_denied(Some(&caller), "mcp.access").await;
            let entitlement = &self.entitlement;
            return Err(format!(
                "missing_entitlement: caller lacks the '{entitlement}' entitlement"
            ));
        }
        if writes && caller.is_read_only {
            self.record_denied(Some(&caller), "mcp.write").await;
            return Err("forbidden: read-only credentials cannot modify data".to_owned());
        }
        Ok(caller)
    }

    async fn caller(&self, request: Option<&Parts>) -> Result<CallerIdentity, Unauthenticated> {
        let request = request.ok_or(Unauthenticated::MissingToken)?;
        match request.extensions.get::<CallerIdentity>() {
            Some(caller) => Ok(caller.clone()), // By `require_token`.
            None => self.authenticate(&request.headers).await,
        }
    }

    async fn authenticate(&self, headers: &HeaderMap) -> Result<CallerIdentity, Unauthenticated> {
        let token = bearer_token(headers).ok_or(Unauthenticated::MissingToken)?;
        match self.authenticator.verify(token, false).await {
            Ok(caller) => Ok(caller),
            Err(AuthError::InvalidToken(_)) => {
                self.record_denied(None, "mcp.auth").await;
                Err(Unauthenticated::InvalidToken)
            }
            Err(AuthError::Unavailable(reason)) => {
                tracing::error!(reason, "cannot validate a credential");
                Err(Unauthenticated::Unavailable)
            }
        }
    }

    /// The organizations the caller may see.
    pub fn scope(&self, caller: &CallerIdentity) -> Option<BTreeSet<String>> {
        caller.allowed_organizations(&self.entitlement)
    }

    async fn record_denied(&self, caller: Option<&CallerIdentity>, operation: &str) {
        if let Err(error) = self.app.record_denied(caller, operation, None).await {
            tracing::error!(%error, "cannot record a denied call");
        }
    }
}

#[derive(Clone)]
pub struct Gate {
    pub access: Arc<Access>,
    pub resource_metadata_url: String,
}

/// Refuse requests without a valid token in the way that makes clients start a sign-in.
pub async fn require_token(State(gate): State<Gate>, mut request: Request, next: Next) -> Response {
    match gate.access.authenticate(request.headers()).await {
        Ok(caller) => {
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        Err(refusal) => refused(refusal, &gate.resource_metadata_url),
    }
}

fn refused(refusal: Unauthenticated, metadata: &str) -> Response {
    let (error, description) = match refusal {
        Unauthenticated::Unavailable => {
            let body = json!({ "error": "temporarily_unavailable" });
            return (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response();
        }
        Unauthenticated::MissingToken => ("", "a bearer token is required"),
        Unauthenticated::InvalidToken => {
            (r#"error="invalid_token", "#, "the token is invalid or has expired: sign in again")
        }
    };
    let challenge = format!(r#"Bearer {error}resource_metadata="{metadata}""#);
    let body = json!({ "error": "invalid_token", "error_description": description });
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, challenge)], Json(body)).into_response()
}
