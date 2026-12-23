//! API keys issued by Mnemosyne.

use std::sync::Arc;

use async_trait::async_trait;
use mnemosyne_core::domain::api_keys::{API_KEY_PREFIX, hash};
use mnemosyne_core::domain::entities::{ApiKey, now};
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{ApiKeyStore, AuthError, Authenticator};

/// Accepts API keys, and hands every other credential to the next authenticator.
pub struct ApiKeyAuthenticator {
    keys: Arc<dyn ApiKeyStore>,
    next: Arc<dyn Authenticator>,
    entitlement: String,
}

impl ApiKeyAuthenticator {
    pub fn new(
        keys: Arc<dyn ApiKeyStore>,
        next: Arc<dyn Authenticator>,
        entitlement: String,
    ) -> Self {
        Self { keys, next, entitlement }
    }

    /// An entitled caller that can only read, limited to the organizations of the key.
    fn identity(&self, key: ApiKey) -> CallerIdentity {
        let subject = format!("apikey:{}", key.id);
        let organizations = key.allowed_organizations.unwrap_or_default();
        let entitlements = if organizations.is_empty() {
            [self.entitlement.clone()].into()
        } else {
            organizations
                .iter()
                .map(|login| format!("{}:{}", self.entitlement, login.to_lowercase()))
                .collect()
        };
        CallerIdentity {
            client_id: Some(subject.clone()),
            subject,
            username: Some(key.label),
            entitlements,
            is_read_only: true,
            ..CallerIdentity::default()
        }
    }
}

#[async_trait]
impl Authenticator for ApiKeyAuthenticator {
    async fn verify(
        &self,
        token: &str,
        force_introspection: bool,
    ) -> Result<CallerIdentity, AuthError> {
        if !token.starts_with(API_KEY_PREFIX) {
            return self.next.verify(token, force_introspection).await;
        }
        let found = self.keys.get_by_hash(&hash(token)).await.map_err(|error| {
            tracing::error!("cannot look up an API key: {error:#}");
            AuthError::Unavailable("API keys cannot be checked right now".to_owned())
        })?;
        match found {
            Some(key) if key.is_valid(now()) => Ok(self.identity(key)),
            _ => Err(AuthError::InvalidToken("invalid or expired API key".to_owned())),
        }
    }
}
