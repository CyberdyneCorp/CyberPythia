//! Lifecycle of GitHub credentials. Views never contain the credential.

use std::collections::HashMap;

use chrono::Duration;
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

use super::App;
use crate::domain::entities::{GitHubConnection, missing_permissions, now};
use crate::domain::enums::{ConnectionKind, ConnectionStatus};
use crate::domain::signed_state;
use crate::domain::text::{strip, truncate_chars};
use crate::error::{AppError, AppResult};
use crate::ports::{CredentialInfo, GitHubError, Job};

const TOKEN_HINT_CHARS: usize = 4;
const MAX_APP_NAME_CHARS: usize = 34;
const STATE_LIFETIME_MINUTES: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectionView {
    pub id: Uuid,
    pub owner: String,
    pub owner_type: String,
    pub kind: ConnectionKind,
    pub token_hint: String,
    pub permissions: Vec<String>,
    pub status: ConnectionStatus,
    pub installation_id: Option<String>,
    pub repository_count: usize,
}

/// What the browser posts to GitHub to create the App.
#[derive(Debug, Clone, PartialEq)]
pub struct AppManifest {
    pub manifest: Value,
    pub post_url: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConnectionHealth {
    Working { status: ConnectionStatus, permissions: Vec<String>, rate_limit: Value },
    Broken,
}

/// Parts of a connection that depend on how it was made.
struct Credential {
    kind: ConnectionKind,
    status: ConnectionStatus,
    encrypted_token: Option<Vec<u8>>,
    token_hint: String,
    app: Option<AppParts>,
}

struct AppParts {
    app_id: String,
    installation_id: Option<String>,
    encrypted_private_key: Vec<u8>,
    encrypted_webhook_secret: Vec<u8>,
}

impl App {
    /// Check an access token with GitHub, then store it encrypted.
    pub async fn connect_token(&self, token: &str) -> AppResult<ConnectionView> {
        let info = self.ports.github.validate_token(token).await.map_err(rejected)?;
        let missing = missing_permissions(&info.permissions);
        if !missing.is_empty() {
            return Err(AppError::MissingPermissions(missing));
        }
        let hint_start = token.chars().count().saturating_sub(TOKEN_HINT_CHARS);
        let credential = Credential {
            kind: ConnectionKind::Pat,
            status: ConnectionStatus::Active,
            encrypted_token: Some(self.ports.cipher.encrypt(token)?),
            token_hint: token.chars().skip(hint_start).collect(),
            app: None,
        };
        self.store_connection(info, credential).await
    }

    /// Register an App installation after issuing a token with it.
    pub async fn connect_app(
        &self,
        app_id: &str,
        installation_id: &str,
        private_key_pem: &str,
        webhook_secret: &str,
    ) -> AppResult<ConnectionView> {
        usable_secret(webhook_secret, "a non-empty webhook secret is required")?;
        let token = self
            .ports
            .github_app
            .installation_token(app_id, installation_id, private_key_pem)
            .await
            .map_err(rejected)?;
        let info =
            self.ports.github.validate_installation_token(&token, None).await.map_err(rejected)?;
        let app =
            self.encrypt_app(app_id, Some(installation_id), private_key_pem, webhook_secret)?;
        self.store_connection(info, app_credential(ConnectionStatus::Active, app)).await
    }

    /// The first step of creating an App: a manifest and where to post it.
    pub fn app_manifest(&self, organization: &str, subject: &str) -> AppManifest {
        let api = self.settings.public_api_base_url.trim_end_matches('/');
        let github = self.github_web_url();
        let expires_at = now() + Duration::minutes(STATE_LIFETIME_MINUTES);
        let state =
            signed_state::sign(&self.settings.state_secret, organization, subject, expires_at);
        let name = format!("Mnemosyne-{organization}");
        let manifest = json!({
            "name": truncate_chars(&name, MAX_APP_NAME_CHARS),
            "url": api,
            "hook_attributes": { "url": format!("{api}/api/v1/webhooks/github"), "active": true },
            "redirect_url": format!("{api}/api/v1/github/app/manifest-callback"),
            // Carries the state so that the redirect after installation can be verified too.
            "setup_url": format!("{api}/api/v1/github/app/setup?state={state}"),
            "setup_on_update": false,
            "public": false,
            "default_permissions": {
                "contents": "read",
                "issues": "read",
                "pull_requests": "read",
                "metadata": "read",
                "vulnerability_alerts": "read",
                "security_events": "read",
            },
            // GitHub always sends installation events and refuses a manifest that lists them.
            "default_events": [
                "push",
                "issues",
                "issue_comment",
                "pull_request",
                "pull_request_review",
                "pull_request_review_comment",
                "repository",
            ],
        });
        let post_url =
            format!("{github}/organizations/{organization}/settings/apps/new?state={state}");
        AppManifest { manifest, post_url, state }
    }

    /// Store the created App as pending; returns the page where the admin installs it.
    pub async fn complete_manifest(
        &self,
        code: &str,
        state: &str,
    ) -> AppResult<(ConnectionView, String)> {
        signed_state::verify(&self.settings.state_secret, state, now())?;
        let created = self.ports.github_app.convert_manifest_code(code).await.map_err(rejected)?;
        usable_secret(&created.webhook_secret, "GitHub returned an empty webhook secret")?;
        // The address comes from a response, so it could redirect to another site.
        if !is_same_origin(&created.html_url, self.github_web_url()) {
            return Err(AppError::InvalidCredential("unexpected GitHub App html_url".to_owned()));
        }
        let app = self.encrypt_app(
            &created.app_id,
            None,
            &created.private_key_pem,
            &created.webhook_secret,
        )?;
        let info = CredentialInfo {
            login: created.owner_login,
            owner_type: "Organization".to_owned(),
            permissions: Vec::new(),
        };
        let credential = app_credential(ConnectionStatus::PendingInstallation, app);
        let view = self.store_connection(info, credential).await?;
        Ok((view, format!("{}/installations/new", created.html_url)))
    }

    /// Activate a pending App connection once the App is installed.
    pub async fn complete_setup(
        &self,
        installation_id: &str,
        state: &str,
    ) -> AppResult<ConnectionView> {
        let state = signed_state::verify(&self.settings.state_secret, state, now())?;
        let organization = state.organization;
        let connection = self.ports.connections.get_by_owner(&organization).await?;
        let mut connection =
            connection.filter(|c| c.kind == ConnectionKind::GitHubApp).ok_or_else(|| {
                AppError::UnknownResource(format!(
                    "no pending GitHub App connection for '{organization}'"
                ))
            })?;
        connection.installation_id = Some(installation_id.to_owned());
        match self.validate_installation(&connection, &organization).await {
            Ok(info) => {
                connection.permissions = sorted(info.permissions);
                self.set_status(&mut connection, ConnectionStatus::Active).await?;
                Ok(view(&connection, 0))
            }
            Err(error) => {
                connection.installation_id = None;
                self.set_status(&mut connection, ConnectionStatus::Broken).await?;
                Err(error)
            }
        }
    }

    async fn validate_installation(
        &self,
        connection: &GitHubConnection,
        organization: &str,
    ) -> AppResult<CredentialInfo> {
        let token = self.token_for(connection).await.map_err(credential_rejected)?;
        let github = &self.ports.github;
        github.validate_installation_token(&token, Some(organization)).await.map_err(rejected)
    }

    pub async fn list_connections(&self) -> AppResult<Vec<ConnectionView>> {
        let connections = self.ports.connections.list_all().await?;
        let counts = self.repository_counts().await?;
        Ok(connections.iter().map(|c| view(c, counts.get(&c.id).copied().unwrap_or(0))).collect())
    }

    /// Check a stored credential, and update the connection's status to match.
    pub async fn test_connection(&self, id: Uuid) -> AppResult<ConnectionHealth> {
        let mut connection = self.connection(id).await?;
        let checked = match self.token_for(&connection).await {
            Ok(token) => self.ports.github.rate_limit(&token).await.map_err(AppError::from),
            Err(error) => Err(error),
        };
        match checked.map_err(credential_rejected) {
            Ok(rate_limit) => {
                if connection.status == ConnectionStatus::Broken {
                    self.set_status(&mut connection, ConnectionStatus::Active).await?;
                }
                Ok(ConnectionHealth::Working {
                    status: connection.status,
                    permissions: connection.permissions,
                    rate_limit,
                })
            }
            Err(AppError::InvalidCredential(_)) => {
                self.set_status(&mut connection, ConnectionStatus::Broken).await?;
                Ok(ConnectionHealth::Broken)
            }
            Err(error) => Err(error),
        }
    }

    /// Queue the deletion of a connection; returns how many repositories go with it.
    pub async fn begin_delete_connection(&self, id: Uuid) -> AppResult<usize> {
        let mut connection = self.connection(id).await?;
        let counts = self.repository_counts().await?;
        self.set_status(&mut connection, ConnectionStatus::Deleting).await?;
        self.ports.queue.enqueue(&Job::DeleteConnection { connection_id: id }, 0.0).await?;
        Ok(counts.get(&id).copied().unwrap_or(0))
    }

    /// The webhook secret of an installation, if there is a usable one.
    pub async fn webhook_secret(&self, installation_id: &str) -> AppResult<Option<String>> {
        let Some(connection) = self.installation(installation_id).await? else { return Ok(None) };
        let Some(encrypted) = connection.encrypted_webhook_secret else { return Ok(None) };
        let secret = self.ports.cipher.decrypt(&encrypted)?;
        // Anyone could sign with an empty secret, so it counts as none.
        Ok(Some(secret).filter(|s| !strip(s).is_empty()))
    }

    pub(super) async fn installation(
        &self,
        installation_id: &str,
    ) -> AppResult<Option<GitHubConnection>> {
        Ok(self.ports.connections.list_all().await?.into_iter().find(|c| {
            c.kind == ConnectionKind::GitHubApp
                && c.installation_id.as_deref() == Some(installation_id)
        }))
    }

    pub(super) async fn connection(&self, id: Uuid) -> AppResult<GitHubConnection> {
        let connection = self.ports.connections.get(id).await?;
        connection.ok_or_else(|| AppError::UnknownResource(format!("connection {id} not found")))
    }

    /// A usable GitHub token of a connection. Never expose it.
    pub(super) async fn credential_for(&self, connection_id: Uuid) -> AppResult<String> {
        self.token_for(&self.connection(connection_id).await?).await
    }

    pub(super) async fn token_for(&self, connection: &GitHubConnection) -> AppResult<String> {
        let missing = |what| anyhow::anyhow!("connection {} has no {what}", connection.id);
        let decrypt = |secret: &Option<Vec<u8>>, what| -> AppResult<String> {
            let encrypted = secret.as_ref().ok_or_else(|| missing(what))?;
            Ok(self.ports.cipher.decrypt(encrypted)?)
        };
        if connection.kind == ConnectionKind::Pat {
            return decrypt(&connection.encrypted_token, "token");
        }
        let app_id = connection.app_id.as_ref().ok_or_else(|| missing("app id"))?;
        let installation_id =
            connection.installation_id.as_ref().ok_or_else(|| missing("installation id"))?;
        let private_key = decrypt(&connection.encrypted_private_key, "private key")?;
        let github_app = &self.ports.github_app;
        Ok(github_app.installation_token(app_id, installation_id, &private_key).await?)
    }

    /// Store a connection, replacing the owner's previous one under the same id.
    async fn store_connection(
        &self,
        info: CredentialInfo,
        credential: Credential,
    ) -> AppResult<ConnectionView> {
        let existing = self.ports.connections.get_by_owner(&info.login).await?;
        let updated_at = now();
        let (app_id, installation_id, encrypted_private_key, encrypted_webhook_secret) =
            credential.app.map_or((None, None, None, None), |app| {
                (
                    Some(app.app_id),
                    app.installation_id,
                    Some(app.encrypted_private_key),
                    Some(app.encrypted_webhook_secret),
                )
            });
        let connection = GitHubConnection {
            id: existing.as_ref().map_or_else(Uuid::new_v4, |c| c.id),
            owner: info.login,
            owner_type: info.owner_type,
            kind: credential.kind,
            encrypted_token: credential.encrypted_token,
            token_hint: credential.token_hint,
            app_id,
            installation_id,
            encrypted_private_key,
            encrypted_webhook_secret,
            permissions: sorted(info.permissions),
            status: credential.status,
            created_at: existing.and_then(|c| c.created_at).or(Some(updated_at)),
            updated_at: Some(updated_at),
        };
        self.ports.connections.save(&connection).await?;
        Ok(view(&connection, 0))
    }

    async fn set_status(
        &self,
        connection: &mut GitHubConnection,
        status: ConnectionStatus,
    ) -> AppResult<()> {
        connection.status = status;
        connection.updated_at = Some(now());
        Ok(self.ports.connections.save(connection).await?)
    }

    fn encrypt_app(
        &self,
        app_id: &str,
        installation_id: Option<&str>,
        private_key_pem: &str,
        webhook_secret: &str,
    ) -> AppResult<AppParts> {
        Ok(AppParts {
            app_id: app_id.to_owned(),
            installation_id: installation_id.map(str::to_owned),
            encrypted_private_key: self.ports.cipher.encrypt(private_key_pem)?,
            encrypted_webhook_secret: self.ports.cipher.encrypt(webhook_secret)?,
        })
    }

    async fn repository_counts(&self) -> AppResult<HashMap<Uuid, usize>> {
        let mut counts = HashMap::new();
        for repository in self.ports.repositories.list_all(false).await? {
            *counts.entry(repository.connection_id).or_default() += 1;
        }
        Ok(counts)
    }

    fn github_web_url(&self) -> &str {
        self.settings.github_web_base_url.trim_end_matches('/')
    }
}

fn app_credential(status: ConnectionStatus, app: AppParts) -> Credential {
    Credential {
        kind: ConnectionKind::GitHubApp,
        status,
        encrypted_token: None,
        token_hint: String::new(),
        app: Some(app),
    }
}

/// GitHub refusing a credential is the caller's problem; anything else is an outage.
fn rejected(error: GitHubError) -> AppError {
    match error {
        GitHubError::Unauthorized(message) | GitHubError::App(message) => {
            AppError::InvalidCredential(message)
        }
        other => AppError::GitHub(other),
    }
}

fn credential_rejected(error: AppError) -> AppError {
    match error {
        AppError::GitHub(error) => rejected(error),
        other => other,
    }
}

/// Anyone could forge deliveries signed with a known, empty secret.
fn usable_secret(secret: &str, message: &str) -> AppResult<()> {
    if strip(secret).is_empty() {
        return Err(AppError::InvalidCredential(message.to_owned()));
    }
    Ok(())
}

fn is_same_origin(url: &str, base: &str) -> bool {
    match (Url::parse(url), Url::parse(base)) {
        (Ok(url), Ok(base)) => url.origin() == base.origin() && url.has_host(),
        _ => false,
    }
}

fn sorted(mut permissions: Vec<String>) -> Vec<String> {
    permissions.sort();
    permissions
}

fn view(connection: &GitHubConnection, repository_count: usize) -> ConnectionView {
    ConnectionView {
        id: connection.id,
        owner: connection.owner.clone(),
        owner_type: connection.owner_type.clone(),
        kind: connection.kind,
        token_hint: connection.token_hint.clone(),
        permissions: connection.permissions.clone(),
        status: connection.status,
        installation_id: connection.installation_id.clone(),
        repository_count,
    }
}
