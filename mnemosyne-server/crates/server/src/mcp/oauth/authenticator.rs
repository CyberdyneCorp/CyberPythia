use std::sync::Arc;

use async_trait::async_trait;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{AuthError, Authenticator, Cipher};

use super::{OAuth, secret};

/// Tells the tokens issued here from API keys and tokens of the identity provider.
const PREFIX: &str = "mnemo_at_";

pub fn new_access_token() -> String {
    format!("{PREFIX}{}", secret::random())
}

/// Resolves the tokens issued here to those of the identity provider.
pub struct OAuthAuthenticator {
    oauth: OAuth,
    inner: Arc<dyn Authenticator>,
}

impl OAuthAuthenticator {
    pub fn new(oauth: OAuth, inner: Arc<dyn Authenticator>) -> Self {
        Self { oauth, inner }
    }

    async fn upstream_token(&self, token: &str) -> anyhow::Result<Option<String>> {
        let found = self.oauth.0.store.encrypted_access_token(&secret::hash(token)).await?;
        found.map(|encrypted| self.oauth.0.cipher.decrypt(&encrypted)).transpose()
    }
}

#[async_trait]
impl Authenticator for OAuthAuthenticator {
    async fn verify(
        &self,
        token: &str,
        force_introspection: bool,
    ) -> Result<CallerIdentity, AuthError> {
        if !token.starts_with(PREFIX) {
            return self.inner.verify(token, force_introspection).await;
        }
        let upstream = self.upstream_token(token).await;
        let upstream = upstream.map_err(|error| AuthError::Unavailable(format!("{error:#}")))?;
        let upstream =
            upstream.ok_or_else(|| AuthError::InvalidToken("unknown OAuth token".to_owned()))?;
        self.inner.verify(&upstream, force_introspection).await
    }
}
