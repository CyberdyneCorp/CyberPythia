//! Exchanging codes and refresh tokens, and revoking (RFC 7009).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use mnemosyne_core::ports::Cipher;
use mnemosyne_postgres::{Grant, NewToken, OAuthClient, TokenKind};
use serde_json::json;
use subtle::ConstantTimeEq;
use url::{Url, form_urlencoded};
use uuid::Uuid;

use super::error::OAuthError;
use super::upstream::UpstreamError;
use super::{OAuth, Parameters, authenticator, clients, secret};

/// The identity provider decides how long a session really lasts.
const REFRESH_LIFETIME: chrono::Duration = chrono::Duration::days(365);

pub async fn issue(
    State(oauth): State<OAuth>,
    headers: HeaderMap,
    body: String,
) -> Result<Response, OAuthError> {
    let (client, form) = authenticate(&oauth, &headers, &body).await?;
    let grant = match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => exchange_code(&oauth, &client, &form).await?,
        Some("refresh_token") => refresh(&oauth, &client, &form).await?,
        _ => {
            let description = "grant_type must be authorization_code or refresh_token";
            return Err(OAuthError::new("unsupported_grant_type", description));
        }
    };
    issue_tokens(&oauth, &grant).await
}

pub async fn revoke(
    State(oauth): State<OAuth>,
    headers: HeaderMap,
    body: String,
) -> Result<Response, OAuthError> {
    let (client, form) = authenticate(&oauth, &headers, &body).await?;
    let token = required(&form, "token")?;
    oauth.0.store.revoke_token(&secret::hash(token), client.id).await?;
    // The answer is the same for unknown tokens.
    Ok((StatusCode::OK, [(header::CACHE_CONTROL, "no-store")]).into_response())
}

/// The client that calls. Clients have no secret; codes are protected by PKCE instead.
async fn authenticate(
    oauth: &OAuth,
    headers: &HeaderMap,
    body: &str,
) -> Result<(OAuthClient, Parameters), OAuthError> {
    let form: Parameters = form_urlencoded::parse(body.as_bytes()).into_owned().collect();
    let id = form.get("client_id").cloned().or_else(|| basic_user(headers));
    let id: Uuid = id.and_then(|id| id.parse().ok()).ok_or_else(OAuthError::invalid_client)?;
    let client = oauth.0.store.client(id).await?.ok_or_else(OAuthError::invalid_client)?;
    Ok((client, form))
}

/// Some clients send their id like this, although they have no secret.
fn basic_user(headers: &HeaderMap) -> Option<String> {
    let encoded = headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Basic ")?;
    let credentials = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
    Some(credentials.split_once(':')?.0.to_owned())
}

fn required<'a>(form: &'a Parameters, name: &str) -> Result<&'a str, OAuthError> {
    let value = form.get(name).map(String::as_str).filter(|value| !value.is_empty());
    value.ok_or_else(|| OAuthError::new("invalid_request", format!("{name} is required")))
}

fn invalid_grant(description: &str) -> OAuthError {
    OAuthError::new("invalid_grant", description)
}

async fn exchange_code(
    oauth: &OAuth,
    client: &OAuthClient,
    form: &Parameters,
) -> Result<Grant, OAuthError> {
    let code = secret::hash(required(form, "code")?);
    let verifier = required(form, "code_verifier")?;
    let redeemed = oauth.0.store.redeem(TokenKind::Code, &code, client.id).await?;
    let grant = redeemed.ok_or_else(|| invalid_grant("the code is not valid"))?;
    let challenge = secret::challenge(verifier);
    if !bool::from(challenge.as_bytes().ct_eq(grant.code_challenge.as_bytes())) {
        return Err(invalid_grant("code_verifier does not match the code_challenge"));
    }
    let redirect_uri = form.get("redirect_uri").map(|uri| Url::parse(uri));
    if redirect_uri.is_some_and(|uri| uri.ok() != Url::parse(&grant.redirect_uri).ok()) {
        return Err(invalid_grant("redirect_uri is not the one of the authorization request"));
    }
    Ok(grant)
}

/// The grant with fresh tokens of the identity provider.
async fn refresh(
    oauth: &OAuth,
    client: &OAuthClient,
    form: &Parameters,
) -> Result<Grant, OAuthError> {
    let token = secret::hash(required(form, "refresh_token")?);
    let redeemed = oauth.0.store.redeem(TokenKind::Refresh, &token, client.id).await?;
    let mut grant = redeemed.ok_or_else(|| invalid_grant("the refresh token is not valid"))?;
    let refreshed = refresh_upstream(oauth, &mut grant, form).await;
    match &refreshed {
        // The session has ended at the identity provider.
        Err(error) if error.code == "invalid_grant" => {
            oauth.0.store.revoke_grant(grant.id).await?;
        }
        // The client can try again.
        Err(_) => oauth.0.store.restore(&token, Utc::now() + REFRESH_LIFETIME).await?,
        Ok(()) => {}
    }
    refreshed.map(|()| grant)
}

async fn refresh_upstream(
    oauth: &OAuth,
    grant: &mut Grant,
    form: &Parameters,
) -> Result<(), OAuthError> {
    let scopes = clients::scopes(form.get("scope").map(String::as_str), &grant.scopes)
        .map_err(|reason| OAuthError::new("invalid_scope", reason))?;
    let cipher = &oauth.0.cipher;
    let Some(encrypted) = &grant.encrypted_refresh_token else {
        return Err(invalid_grant("the session cannot be extended"));
    };
    let tokens = match oauth.0.upstream.refresh(&cipher.decrypt(encrypted)?, &scopes).await {
        Ok(tokens) => tokens,
        Err(UpstreamError::Refused(_)) => return Err(invalid_grant("the session has ended")),
        Err(error) => {
            tracing::error!(%error, "cannot refresh a session");
            return Err(OAuthError::unavailable());
        }
    };
    grant.encrypted_access_token = cipher.encrypt(&tokens.access_token)?;
    if let Some(replacement) = tokens.refresh_token {
        grant.encrypted_refresh_token = Some(cipher.encrypt(&replacement)?);
    }
    grant.access_expires_at = tokens.expires_at;
    grant.scopes = tokens.scopes.unwrap_or(scopes);
    Ok(())
}

async fn issue_tokens(oauth: &OAuth, grant: &Grant) -> Result<Response, OAuthError> {
    let access_token = authenticator::new_access_token();
    let refresh_token = grant.encrypted_refresh_token.is_some().then(secret::random);
    let access_hash = secret::hash(&access_token);
    let refresh_hash = refresh_token.as_deref().map(secret::hash);
    let mut tokens = vec![NewToken {
        kind: TokenKind::Access,
        hash: &access_hash,
        expires_at: grant.access_expires_at,
    }];
    tokens.extend(refresh_hash.as_ref().map(|hash| NewToken {
        kind: TokenKind::Refresh,
        hash,
        expires_at: Utc::now() + REFRESH_LIFETIME,
    }));
    if !oauth.0.store.renew_grant(grant, &tokens).await? {
        return Err(invalid_grant("the session has ended"));
    }
    let mut answer = json!({
        "access_token": access_token,
        "token_type": "Bearer",
        "expires_in": (grant.access_expires_at - Utc::now()).num_seconds().max(0),
        "scope": grant.scopes.join(" "),
    });
    if let Some(token) = refresh_token {
        answer["refresh_token"] = token.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(answer)).into_response())
}
