//! OAuth for MCP clients that register themselves, such as claude.ai.
//!
//! The identity provider only knows Mnemosyne, so Mnemosyne is an authorization server for the
//! clients and a client of the identity provider. Clients get tokens that mean nothing elsewhere;
//! each stands for a token of the identity provider, which decides what the user may do.

mod authenticator;
mod clients;
mod error;
mod page;
mod secret;
mod sign_in;
mod tokens;
mod upstream;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use mnemosyne_core::ports::Authenticator;
use mnemosyne_postgres::PgOAuthStore;
use serde_json::{Value, json};
use tokio::time::{MissedTickBehavior, interval};
use tokio_util::sync::CancellationToken;
use tower_http::cors::{Any, CorsLayer};

use self::authenticator::OAuthAuthenticator;
use self::upstream::Upstream;
use crate::body;
use crate::cipher::TokenCipher;
use crate::config::Settings;
use crate::rest::{Bucket, RateLimiter};

const MAX_BODY_BYTES: usize = 16 * 1024;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(10 * 60);

const REGISTER: &str = "/register";

/// Parameters of a request. The last one counts if one is repeated.
type Parameters = HashMap<String, String>;

#[derive(Clone)]
pub struct OAuth(Arc<Inner>);

struct Inner {
    store: PgOAuthStore,
    cipher: TokenCipher,
    upstream: Upstream,
    /// Without a slash at the end.
    base_url: String,
    redirect_path: String,
    scopes: Vec<String>,
}

impl OAuth {
    /// `None` when it is disabled.
    pub fn new(
        store: PgOAuthStore,
        http: reqwest::Client,
        settings: &Settings,
    ) -> anyhow::Result<Option<Self>> {
        let mcp = &settings.mcp;
        if !mcp.oauth_enabled {
            return Ok(None);
        }
        let base_url = mcp.public_base_url.trim_end_matches('/').to_owned();
        Ok(Some(Self(Arc::new(Inner {
            store,
            cipher: TokenCipher::derived(&settings.token_encryption_key, "mnemosyne/mcp-oauth/v1")?,
            upstream: Upstream::new(http, mcp, format!("{base_url}{}", mcp.redirect_path))?,
            base_url,
            redirect_path: mcp.redirect_path.clone(),
            scopes: mcp.scopes.clone(),
        }))))
    }

    /// Accept the tokens issued here besides those that `inner` knows.
    pub fn authenticator(&self, inner: Arc<dyn Authenticator>) -> Arc<dyn Authenticator> {
        Arc::new(OAuthAuthenticator::new(self.clone(), inner))
    }

    pub(crate) fn router(&self, limiter: Arc<RateLimiter>) -> Router {
        let limited = from_fn_with_state(limiter, limit);
        // Called by clients that run in a browser, such as the MCP Inspector. They do not use
        // cookies.
        let cors = CorsLayer::new().allow_origin(Any).allow_methods(Any).allow_headers(Any);
        let for_clients = Router::new()
            .route("/.well-known/oauth-protected-resource", get(resource_metadata))
            .route("/.well-known/oauth-protected-resource/mcp", get(resource_metadata))
            .route("/.well-known/oauth-authorization-server", get(server_metadata))
            .route(REGISTER, post(clients::register))
            .route("/token", post(tokens::issue))
            .route("/revoke", post(tokens::revoke))
            .layer(limited.clone())
            .layer(cors);
        let for_users = Router::new()
            .route("/authorize", get(sign_in::authorize))
            .route("/consent", post(sign_in::consent))
            .route(&self.0.redirect_path, get(sign_in::callback))
            .layer(limited);
        for_clients
            .merge(for_users)
            .layer(from_fn_with_state(MAX_BODY_BYTES, body::buffered))
            .with_state(self.clone())
    }

    /// Delete what has expired, until `stop` is cancelled.
    pub async fn clean_up(self, stop: CancellationToken) -> anyhow::Result<()> {
        let mut interval = interval(CLEANUP_INTERVAL);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        while stop.run_until_cancelled(interval.tick()).await.is_some() {
            if let Err(error) = self.0.store.delete_expired().await {
                tracing::error!(error = format!("{error:#}"), "cannot delete expired sign-ins");
            }
        }
        Ok(())
    }

    /// Where clients learn how to sign in, for the `WWW-Authenticate` header.
    pub fn resource_metadata_url(&self) -> String {
        format!("{}/.well-known/oauth-protected-resource/mcp", self.0.base_url)
    }

    fn resource(&self) -> String {
        format!("{}/mcp", self.0.base_url)
    }
}

/// Anyone may call these endpoints, so requests count for the address of the client.
async fn limit(State(limiter): State<Arc<RateLimiter>>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path();
    let bucket = if path == REGISTER { Bucket::Registration } else { Bucket::Default };
    match limiter.count(bucket, &limiter.client_address(&parts), path) {
        Ok(()) => next.run(Request::from_parts(parts, body)).await,
        Err(refusal) => refusal.into_response(),
    }
}

async fn resource_metadata(State(oauth): State<OAuth>) -> Response {
    metadata(json!({
        "resource": oauth.resource(),
        "authorization_servers": [format!("{}/", oauth.0.base_url)],
        "scopes_supported": oauth.0.scopes,
        "bearer_methods_supported": ["header"],
    }))
}

async fn server_metadata(State(oauth): State<OAuth>) -> Response {
    let base = &oauth.0.base_url;
    metadata(json!({
        "issuer": format!("{base}/"),
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "registration_endpoint": format!("{base}/register"),
        "revocation_endpoint": format!("{base}/revoke"),
        "scopes_supported": oauth.0.scopes,
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
    }))
}

fn metadata(document: Value) -> Response {
    ([(header::CACHE_CONTROL, "public, max-age=3600")], Json(document)).into_response()
}
