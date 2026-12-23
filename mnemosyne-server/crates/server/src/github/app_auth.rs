//! GitHub App authentication: a signed App token is exchanged for an installation token.

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use mnemosyne_core::domain::entities::{Timestamp, now};
use mnemosyne_core::ports::{AppCredentials, GitHubAppAuth, GitHubError, GitHubResult};
use reqwest::StatusCode;
use reqwest::header::ACCEPT;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::sync::Mutex;

use super::{ACCEPT_JSON, API_VERSION, encode_path};

const TIMEOUT: Duration = Duration::from_secs(15);
/// GitHub accepts at most ten minutes.
const APP_TOKEN_LIFETIME_SECONDS: i64 = 540;
/// Tolerates a GitHub clock that is behind.
const BACKDATE_SECONDS: i64 = 60;
const REFRESH_MARGIN: chrono::TimeDelta = chrono::TimeDelta::seconds(60);
const DEFAULT_LIFETIME: chrono::TimeDelta = chrono::TimeDelta::hours(1);

pub struct AppAuthenticator {
    http: reqwest::Client,
    api_url: String,
    /// By App and installation.
    tokens: Mutex<HashMap<(String, String), InstallationToken>>,
}

struct InstallationToken {
    value: String,
    expires_at: Timestamp,
}

#[derive(Deserialize)]
struct TokenAnswer {
    token: String,
    expires_at: Option<Timestamp>,
}

#[derive(Deserialize)]
struct Conversion {
    id: i64,
    pem: String,
    webhook_secret: Option<String>,
    owner: Owner,
    html_url: String,
}

#[derive(Deserialize)]
struct Owner {
    login: String,
}

impl AppAuthenticator {
    pub fn new(http: reqwest::Client, api_url: &str) -> Self {
        Self { http, api_url: api_url.to_owned(), tokens: Mutex::default() }
    }

    /// POST without a body. GitHub answers 201 to both requests used here.
    async fn create<T: DeserializeOwned>(
        &self,
        path: &str,
        bearer: Option<&str>,
        what: &str,
    ) -> GitHubResult<T> {
        let mut request = self
            .http
            .post(format!("{}{path}", self.api_url))
            .timeout(TIMEOUT)
            .header(ACCEPT, ACCEPT_JSON)
            .header("X-GitHub-Api-Version", API_VERSION);
        if let Some(token) = bearer {
            request = request.bearer_auth(token);
        }
        let failed = |error: reqwest::Error| {
            GitHubError::App(format!("{what} request failed: {}", error.without_url()))
        };
        let response = request.send().await.map_err(failed)?;
        let status = response.status();
        if status != StatusCode::CREATED {
            return Err(GitHubError::App(format!("GitHub rejected the {what}: {status}")));
        }
        response.json().await.map_err(failed)
    }
}

#[async_trait]
impl GitHubAppAuth for AppAuthenticator {
    async fn installation_token(
        &self,
        app_id: &str,
        installation_id: &str,
        private_key_pem: &str,
    ) -> GitHubResult<String> {
        let id = (app_id.to_owned(), installation_id.to_owned());
        if let Some(token) = self.tokens.lock().await.get(&id)
            && now() < token.expires_at - REFRESH_MARGIN
        {
            return Ok(token.value.clone());
        }
        let app_token = app_token(app_id, private_key_pem)?;
        let path = format!("/app/installations/{}/access_tokens", encode_path(installation_id));
        let answer: TokenAnswer =
            self.create(&path, Some(&app_token), "installation token").await?;
        let expires_at = answer.expires_at.unwrap_or_else(|| now() + DEFAULT_LIFETIME);
        let token = InstallationToken { value: answer.token.clone(), expires_at };
        self.tokens.lock().await.insert(id, token);
        Ok(answer.token)
    }

    async fn convert_manifest_code(&self, code: &str) -> GitHubResult<AppCredentials> {
        let path = format!("/app-manifests/{}/conversions", encode_path(code));
        let app: Conversion = self.create(&path, None, "manifest conversion").await?;
        Ok(AppCredentials {
            app_id: app.id.to_string(),
            private_key_pem: app.pem,
            webhook_secret: app.webhook_secret.unwrap_or_default(),
            owner_login: app.owner.login,
            html_url: app.html_url,
        })
    }
}

fn app_token(app_id: &str, private_key_pem: &str) -> GitHubResult<String> {
    let issued_at = now().timestamp();
    let claims = json!({
        "iat": issued_at - BACKDATE_SECONDS,
        "exp": issued_at + APP_TOKEN_LIFETIME_SECONDS,
        "iss": app_id,
    });
    EncodingKey::from_rsa_pem(private_key_pem.as_bytes())
        .and_then(|key| encode(&Header::new(Algorithm::RS256), &claims, &key))
        .map_err(|error| GitHubError::App(format!("could not sign the App token: {error}")))
}
