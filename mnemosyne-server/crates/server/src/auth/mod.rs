//! Validation of bearer credentials: Mnemosyne API keys and access tokens of the identity
//! provider (Pyloros, formerly CyberdyneAuth).

mod api_keys;
mod claims;
mod introspection;
mod jwks;

use async_trait::async_trait;
use axum::http::{HeaderMap, header};
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{AuthError, Authenticator};

pub use api_keys::ApiKeyAuthenticator;
use introspection::IntrospectionVerifier;
use jwks::JwksVerifier;

use crate::config::{Auth, ValidationMode};

/// Checks access tokens.
///
/// Tokens are validated locally first, except in introspection mode. The identity provider is asked
/// besides when a token does not state its entitlements, and on request.
pub struct TokenAuthenticator {
    mode: ValidationMode,
    jwks: JwksVerifier,
    introspection: IntrospectionVerifier,
}

impl TokenAuthenticator {
    pub fn new(http: reqwest::Client, settings: &Auth) -> Self {
        Self {
            mode: settings.mode,
            jwks: JwksVerifier::new(http.clone(), settings),
            introspection: IntrospectionVerifier::new(http, settings),
        }
    }
}

#[async_trait]
impl Authenticator for TokenAuthenticator {
    async fn verify(
        &self,
        token: &str,
        force_introspection: bool,
    ) -> Result<CallerIdentity, AuthError> {
        if self.mode == ValidationMode::Introspect {
            return self.introspection.verify(token).await;
        }
        let claims = self.jwks.verify(token).await?;
        if claims.states_entitlements() && !force_introspection {
            Ok(claims.into_identity())
        } else {
            self.introspection.verify(token).await
        }
    }
}

fn unavailable(what: &str, error: reqwest::Error) -> AuthError {
    AuthError::Unavailable(format!("{what}: {}", error.without_url()))
}

/// The credential of an `Authorization: Bearer` header.
pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers.get(header::AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}
