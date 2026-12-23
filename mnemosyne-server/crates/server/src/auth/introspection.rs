//! Validation by the identity provider (RFC 7662), which also knows about revoked tokens.

use std::time::{Duration, Instant};

use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::AuthError;
use reqwest::StatusCode;
use serde::Deserialize;
use tokio::sync::Mutex;

use super::claims::Claims;
use super::unavailable;
use crate::config::Auth;

const TIMEOUT: Duration = Duration::from_secs(10);
/// How long before its expiry the service token is replaced.
const REFRESH_MARGIN: Duration = Duration::from_secs(60);
const DEFAULT_LIFETIME_SECONDS: u64 = 900;

pub struct IntrospectionVerifier {
    http: reqwest::Client,
    introspection_url: String,
    token_url: String,
    client_id: String,
    client_secret: String,
    service_audience: String,
    service_token: Mutex<Option<ServiceToken>>,
}

/// Mnemosyne's own token, which authorizes it to introspect others.
#[derive(Clone)]
struct ServiceToken {
    value: String,
    refresh_at: Instant,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct IntrospectionAnswer {
    #[serde(default)]
    active: bool,
    #[serde(flatten)]
    claims: Claims,
}

impl IntrospectionVerifier {
    pub fn new(http: reqwest::Client, settings: &Auth) -> Self {
        Self {
            http,
            introspection_url: settings.introspection_url.clone(),
            token_url: settings.token_url.clone(),
            client_id: settings.client_id.clone(),
            client_secret: settings.client_secret.clone(),
            service_audience: settings.service_audience.clone(),
            service_token: Mutex::default(),
        }
    }

    pub async fn verify(&self, token: &str) -> Result<CallerIdentity, AuthError> {
        let service_token = self.service_token(None).await?;
        let mut response = self.introspect(token, &service_token).await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            let replacement = self.service_token(Some(&service_token)).await?;
            response = self.introspect(token, &replacement).await?;
        }
        let status = response.status();
        if status != StatusCode::OK {
            return Err(AuthError::Unavailable(format!("introspection failed: {status}")));
        }
        let answer: IntrospectionAnswer =
            response.json().await.map_err(|error| unavailable("introspection failed", error))?;
        if !answer.active {
            return Err(AuthError::InvalidToken("token is not active".to_owned()));
        }
        if !answer.claims.accepts_audience(&self.service_audience) {
            return Err(AuthError::InvalidToken("token is for another service".to_owned()));
        }
        Ok(answer.claims.into_identity())
    }

    async fn introspect(
        &self,
        token: &str,
        service_token: &str,
    ) -> Result<reqwest::Response, AuthError> {
        let request = self.http.post(&self.introspection_url).bearer_auth(service_token);
        self.send(request.form(&[("token", token)])).await
    }

    /// The cached service token, or a new one if it is about to expire or equals `rejected`.
    async fn service_token(&self, rejected: Option<&str>) -> Result<String, AuthError> {
        let mut cached = self.service_token.lock().await;
        if let Some(token) = cached.as_ref()
            && Instant::now() < token.refresh_at
            && rejected != Some(token.value.as_str())
        {
            return Ok(token.value.clone());
        }
        let token = self.request_service_token().await?;
        *cached = Some(token.clone());
        Ok(token.value)
    }

    async fn request_service_token(&self) -> Result<ServiceToken, AuthError> {
        let request = self.http.post(&self.token_url).form(&[
            ("grant_type", "client_credentials"),
            ("client_id", &self.client_id),
            ("client_secret", &self.client_secret),
        ]);
        let response = self.send(request).await?;
        let failed = "service token acquisition failed";
        let status = response.status();
        if status != StatusCode::OK {
            return Err(AuthError::Unavailable(format!("{failed}: {status}")));
        }
        let answer: TokenAnswer =
            response.json().await.map_err(|error| unavailable(failed, error))?;
        let lifetime = Duration::from_secs(answer.expires_in.unwrap_or(DEFAULT_LIFETIME_SECONDS));
        let refresh_at = Instant::now() + lifetime.saturating_sub(REFRESH_MARGIN);
        Ok(ServiceToken { value: answer.access_token, refresh_at })
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, AuthError> {
        let result = request.timeout(TIMEOUT).send().await;
        result.map_err(|error| unavailable("auth plane unreachable", error))
    }
}
