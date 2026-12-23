//! Registration of clients (RFC 7591), and the addresses they may send users back to.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use mnemosyne_postgres::OAuthClient;
use serde::Deserialize;
use serde_json::{Value, json};
use url::{Host, Url};
use uuid::Uuid;

use super::OAuth;
use super::error::OAuthError;

const MAX_REDIRECT_URIS: usize = 20;
const MAX_REDIRECT_URI_LENGTH: usize = 2000;
const MAX_NAME_LENGTH: usize = 200;
/// Schemes that run or show content in the browser instead of opening an application.
const UNSAFE_SCHEMES: [&str; 7] =
    ["javascript", "data", "file", "vbscript", "blob", "about", "view-source"];

/// Other fields are allowed and ignored.
#[derive(Deserialize)]
struct Registration {
    redirect_uris: Vec<String>,
    client_name: Option<String>,
    scope: Option<String>,
    grant_types: Option<Vec<String>>,
    response_types: Option<Vec<String>>,
}

pub async fn register(State(oauth): State<OAuth>, body: String) -> Result<Response, OAuthError> {
    let registration: Registration = serde_json::from_str(&body).map_err(refused)?;
    let client = accept(registration, &oauth.0.scopes)?;
    oauth.0.store.add_client(&client).await?;
    Ok((StatusCode::CREATED, Json(description(&client))).into_response())
}

fn description(client: &OAuthClient) -> Value {
    let mut description = json!({
        "client_id": client.id,
        "client_id_issued_at": Utc::now().timestamp(),
        "redirect_uris": client.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        // Clients are applications of users and cannot keep a secret.
        "token_endpoint_auth_method": "none",
        "scope": client.scopes.join(" "),
    });
    if let Some(name) = &client.name {
        description["client_name"] = name.as_str().into();
    }
    description
}

fn refused(reason: impl ToString) -> OAuthError {
    OAuthError::new("invalid_client_metadata", reason.to_string())
}

fn accept(registration: Registration, supported: &[String]) -> Result<OAuthClient, OAuthError> {
    let includes = |list: &Option<Vec<String>>, value: &str| {
        list.as_ref().is_none_or(|list| list.iter().any(|item| item == value))
    };
    if !includes(&registration.grant_types, "authorization_code") {
        return Err(refused("grant_types must include authorization_code"));
    }
    if !includes(&registration.response_types, "code") {
        return Err(refused("response_types must include code"));
    }
    let name = registration.client_name.filter(|name| !name.trim().is_empty());
    if name.as_ref().is_some_and(|name| name.chars().count() > MAX_NAME_LENGTH) {
        return Err(refused("client_name is too long"));
    }
    let redirect_uris = registration.redirect_uris;
    if redirect_uris.is_empty() || redirect_uris.len() > MAX_REDIRECT_URIS {
        return Err(refused(format!("redirect_uris must have 1 to {MAX_REDIRECT_URIS} items")));
    }
    if let Some(refused) = redirect_uris.iter().find(|uri| !is_allowed(uri)) {
        let description = format!("redirect URI '{refused}' is not allowed");
        return Err(OAuthError::new("invalid_redirect_uri", description));
    }
    let scopes = scopes(registration.scope.as_deref(), supported).map_err(refused)?;
    Ok(OAuthClient { id: Uuid::new_v4(), name, redirect_uris, scopes })
}

/// The requested scopes, or all that are `allowed` if none are requested.
pub fn scopes(requested: Option<&str>, allowed: &[String]) -> Result<Vec<String>, String> {
    let requested: Vec<String> =
        requested.unwrap_or_default().split_whitespace().map(str::to_owned).collect();
    if requested.is_empty() {
        return Ok(allowed.to_vec());
    }
    match requested.iter().find(|scope| !allowed.contains(scope)) {
        Some(scope) => Err(format!("scope '{scope}' is not allowed")),
        None => Ok(requested),
    }
}

/// HTTPS addresses, addresses of the user's own computer, and schemes of native applications.
fn is_allowed(uri: &str) -> bool {
    let Ok(url) = Url::parse(uri) else { return false };
    let is_plain = uri.len() <= MAX_REDIRECT_URI_LENGTH
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    is_plain
        && match url.scheme() {
            "https" => true,
            "http" => is_loopback(&url),
            scheme => !UNSAFE_SCHEMES.contains(&scheme),
        }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// The address to send the user back to, if the client registered it. Without `requested`, the
/// only one that is registered.
pub fn redirect_uri(client: &OAuthClient, requested: Option<&str>) -> Option<Url> {
    let Some(requested) = requested else {
        let [only] = client.redirect_uris.as_slice() else { return None };
        return Url::parse(only).ok();
    };
    let requested = Url::parse(requested).ok()?;
    let is_registered = client.redirect_uris.iter().any(|registered| {
        Url::parse(registered).is_ok_and(|registered| is_same_address(&requested, &registered))
    });
    is_registered.then_some(requested)
}

/// Native applications listen on a different port each time (RFC 8252, section 7.3).
fn is_same_address(requested: &Url, registered: &Url) -> bool {
    if registered.scheme() != "http" || !is_loopback(registered) {
        return requested == registered;
    }
    let mut registered = registered.clone();
    registered.set_port(requested.port()).is_ok() && *requested == registered
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn users_are_only_sent_to_safe_addresses() {
        for uri in [
            "https://claude.ai/api/mcp/auth_callback",
            "https://example.com/callback?client=1",
            "http://localhost:3000/callback",
            "http://127.0.0.1/callback",
            "http://[::1]:9000/callback",
            "cursor://anysphere.cursor-mcp/oauth/callback",
            "com.example.app:/callback",
        ] {
            assert!(is_allowed(uri), "{uri}");
        }
        let long = format!("https://example.com/{}", "a".repeat(2000));
        for uri in [
            "http://example.com/callback",
            "http://localhost.example.com/callback",
            "http://localhost@example.com/callback",
            "https://user:password@example.com/callback",
            "https://example.com/callback#fragment",
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "file:///etc/passwd",
            "/callback",
            "",
            &long,
        ] {
            assert!(!is_allowed(uri), "{uri}");
        }
    }

    #[test]
    fn only_registered_addresses_are_used() {
        let client = |uris: &[&str]| OAuthClient {
            id: Uuid::new_v4(),
            name: None,
            redirect_uris: uris.iter().map(|uri| (*uri).to_owned()).collect(),
            scopes: vec![],
        };
        let web = client(&["https://claude.ai/callback"]);
        let native = client(&["http://localhost/callback", "http://127.0.0.1:1/callback"]);
        for (client, requested, is_registered) in [
            (&web, Some("https://claude.ai/callback"), true),
            (&web, Some("https://CLAUDE.ai:443/callback"), true),
            (&web, None, true),
            (&web, Some("https://claude.ai/callback/"), false),
            (&web, Some("https://claude.ai/callback?next=x"), false),
            (&web, Some("https://claude.ai/callback/../other"), false),
            (&web, Some("https://claude.ai/x/../callback"), true),
            (&web, Some("https://claude.ai:8443/callback"), false),
            (&web, Some("https://claude.ai.evil.example/callback"), false),
            (&web, Some("http://claude.ai/callback"), false),
            (&native, Some("http://localhost:54321/callback"), true),
            (&native, Some("http://127.0.0.1:54321/callback"), true),
            (&native, Some("http://localhost:54321/other"), false),
            (&native, Some("https://localhost:54321/callback"), false),
            (&native, Some("http://user@localhost:54321/callback"), false),
            (&native, Some("http://[::1]:54321/callback"), false),
            (&native, None, false),
        ] {
            let found = redirect_uri(client, requested);
            assert_eq!(found.is_some(), is_registered, "{requested:?}");
        }
    }

    #[test]
    fn scopes_must_be_allowed() {
        let allowed = ["openid".to_owned(), "email".to_owned()];
        assert_eq!(scopes(None, &allowed).unwrap(), allowed);
        assert_eq!(scopes(Some(" "), &allowed).unwrap(), allowed);
        assert_eq!(scopes(Some("email"), &allowed).unwrap(), ["email"]);
        assert!(scopes(Some("email admin"), &allowed).is_err());
    }
}
