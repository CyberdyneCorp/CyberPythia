use std::collections::BTreeSet;
use std::sync::Arc;

use axum::http::HeaderMap;
use mnemosyne_core::App;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{AuthError, Authenticator};

use crate::auth::bearer_token;
use crate::config;

/// Decides who may call tools.
pub struct Access {
    app: Arc<App>,
    authenticator: Arc<dyn Authenticator>,
    entitlement: String,
    audience: String,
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

    /// The caller, or why the call is refused.
    pub async fn admit(
        &self,
        headers: Option<&HeaderMap>,
        writes: bool,
    ) -> Result<CallerIdentity, String> {
        let token =
            headers.and_then(bearer_token).ok_or("unauthenticated: missing bearer token")?;
        let caller = match self.authenticator.verify(token, false).await {
            Ok(caller) => caller,
            Err(AuthError::InvalidToken(_)) => {
                return self.deny(None, "mcp.auth", "unauthenticated: invalid token").await;
            }
            Err(AuthError::Unavailable(reason)) => {
                tracing::error!(reason, "cannot validate a credential");
                return Err("auth_unavailable: authentication service unreachable".to_owned());
            }
        };
        if !caller.can_access(&self.entitlement, &self.audience) {
            let entitlement = &self.entitlement;
            let reason =
                format!("missing_entitlement: caller lacks the '{entitlement}' entitlement");
            return self.deny(Some(&caller), "mcp.access", &reason).await;
        }
        if writes && caller.is_read_only {
            let reason = "forbidden: read-only credentials cannot modify data";
            return self.deny(Some(&caller), "mcp.write", reason).await;
        }
        Ok(caller)
    }

    /// The organizations the caller may see.
    pub fn scope(&self, caller: &CallerIdentity) -> Option<BTreeSet<String>> {
        caller.allowed_organizations(&self.entitlement)
    }

    async fn deny(
        &self,
        caller: Option<&CallerIdentity>,
        operation: &str,
        reason: &str,
    ) -> Result<CallerIdentity, String> {
        if let Err(error) = self.app.record_denied(caller, operation, None).await {
            tracing::error!(%error, "cannot record a denied call");
        }
        Err(reason.to_owned())
    }
}
