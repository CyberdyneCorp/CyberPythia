//! The identity provider, seen as its client.

use std::time::Duration;

use anyhow::Context;
use chrono::Utc;
use mnemosyne_core::domain::entities::Timestamp;
use serde::Deserialize;
use url::Url;

use crate::config::Mcp;

const TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_LIFETIME_SECONDS: i64 = 3600;

pub struct Upstream {
    http: reqwest::Client,
    authorize_url: Url,
    token_url: String,
    client_id: String,
    client_secret: String,
    /// The callback that the identity provider knows.
    redirect_uri: String,
}

/// Tokens of the identity provider.
pub struct UpstreamTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Timestamp,
    /// If they differ from the requested ones.
    pub scopes: Option<Vec<String>>,
}

#[derive(Debug, thiserror::Error)]
pub enum UpstreamError {
    #[error("the identity provider refused: {0}")]
    Refused(String),
    #[error("the identity provider is not available: {0}")]
    Unavailable(String),
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    scope: Option<String>,
}

#[derive(Deserialize, Default)]
struct ErrorAnswer {
    #[serde(default)]
    error: String,
}

impl Upstream {
    pub fn new(
        http: reqwest::Client,
        settings: &Mcp,
        redirect_uri: String,
    ) -> anyhow::Result<Self> {
        let authorize_url = Url::parse(&settings.authorize_url)
            .context("MCP_OAUTH_AUTHORIZE_URL is not a valid URL")?;
        Ok(Self {
            http,
            authorize_url,
            token_url: settings.token_url.clone(),
            client_id: settings.client_id.clone(),
            client_secret: settings.client_secret.clone(),
            redirect_uri,
        })
    }

    /// Where the user signs in.
    pub fn sign_in_url(&self, state: &str, scopes: &[String], challenge: &str) -> String {
        let mut url = self.authorize_url.clone();
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("state", state)
            .append_pair("scope", &scopes.join(" "))
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256");
        url.into()
    }

    pub async fn exchange(
        &self,
        code: &str,
        verifier: &str,
    ) -> Result<UpstreamTokens, UpstreamError> {
        self.request(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &self.redirect_uri),
            ("code_verifier", verifier),
        ])
        .await
    }

    pub async fn refresh(
        &self,
        refresh_token: &str,
        scopes: &[String],
    ) -> Result<UpstreamTokens, UpstreamError> {
        self.request(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("scope", &scopes.join(" ")),
        ])
        .await
    }

    async fn request(&self, form: &[(&str, &str)]) -> Result<UpstreamTokens, UpstreamError> {
        let credentials =
            [("client_id", self.client_id.as_str()), ("client_secret", &self.client_secret)];
        let form: Vec<_> = form.iter().copied().chain(credentials).collect();
        let request = self.http.post(&self.token_url).form(&form).timeout(TIMEOUT);
        let unavailable =
            |error: reqwest::Error| UpstreamError::Unavailable(error.without_url().to_string());
        let response = request.send().await.map_err(unavailable)?;
        let status = response.status();
        if !status.is_success() {
            let answer: ErrorAnswer = response.json().await.unwrap_or_default();
            // Other errors are about Mnemosyne, such as a wrong client secret, not the user.
            return Err(if answer.error == "invalid_grant" {
                UpstreamError::Refused(answer.error)
            } else {
                UpstreamError::Unavailable(format!("{status} {}", answer.error))
            });
        }
        let answer: TokenAnswer = response.json().await.map_err(unavailable)?;
        let lifetime = answer.expires_in.unwrap_or(DEFAULT_LIFETIME_SECONDS).clamp(0, 86_400);
        Ok(UpstreamTokens {
            access_token: answer.access_token,
            refresh_token: answer.refresh_token.filter(|token| !token.is_empty()),
            expires_at: Utc::now() + chrono::Duration::seconds(lifetime),
            scopes: answer.scope.map(|s| s.split_whitespace().map(str::to_owned).collect()),
        })
    }
}
