//! The part of a sign-in that happens in the user's browser: consent, the identity provider,
//! and the way back to the client.
//!
//! Anyone can register a client, so the user must see which client gets access. The sign-in is
//! bound to the browser that started it with a cookie: a link that an attacker sends, or a form
//! that another site submits, does not work in the browser of a victim.

use std::borrow::Cow;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use mnemosyne_core::ports::Cipher;
use mnemosyne_postgres::{Grant, NewToken, OAuthClient, SignIn, SignInKey, TokenKind};
use url::{Url, form_urlencoded};
use uuid::Uuid;

use super::error::OAuthError;
use super::upstream::{UpstreamError, UpstreamTokens};
use super::{OAuth, Parameters, clients, page, secret};

/// How long a user may take to sign in.
const SIGN_IN_LIFETIME: Duration = Duration::from_secs(15 * 60);
const CODE_LIFETIME: chrono::Duration = chrono::Duration::minutes(5);
/// The length of an S256 challenge.
const CHALLENGE_LENGTH: usize = 43;

const EXPIRED: &str = "This sign-in has expired, or was started in another browser. Go back to \
    the application and connect again.";

/// An answer for the user when the client cannot be told.
struct Problem(StatusCode, Cow<'static, str>);

impl From<anyhow::Error> for Problem {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!(error = format!("{error:#}"), "a sign-in failed");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "An internal error occurred. Try again later.".into(),
        )
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        page::problem(self.0, &self.1)
    }
}

// -- start --

/// A client sends the user here. Shows what the client asks for.
pub async fn authorize(
    State(oauth): State<OAuth>,
    headers: HeaderMap,
    Query(parameters): Query<Parameters>,
) -> Response {
    let started = start(&oauth, &headers, &parameters).await;
    started.unwrap_or_else(IntoResponse::into_response)
}

async fn start(
    oauth: &OAuth,
    headers: &HeaderMap,
    parameters: &Parameters,
) -> Result<Response, Problem> {
    let id = parameters.get("client_id").and_then(|id| id.parse::<Uuid>().ok());
    let client = match id {
        Some(id) => oauth.0.store.client(id).await?,
        None => None,
    };
    let Some(client) = client else {
        let message = "This application is not registered here. Remove the connection in the \
            application and add it again.";
        return Err(Problem(StatusCode::BAD_REQUEST, message.into()));
    };
    let requested = parameters.get("redirect_uri").map(String::as_str);
    let Some(redirect_uri) = clients::redirect_uri(&client, requested) else {
        let message = "The application asked to send you to an address that it did not register.";
        return Err(Problem(StatusCode::BAD_REQUEST, message.into()));
    };
    let client_state = parameters.get("state").cloned();
    let (challenge, scopes) = match check(oauth, &client, parameters) {
        Ok(accepted) => accepted,
        // Anyone can register an address, so nobody is sent there before they agreed.
        Err(error) => return Err(Problem(StatusCode::BAD_REQUEST, error.description.into())),
    };

    let state = secret::random();
    let browser = browser_cookie(oauth, headers).unwrap_or_else(secret::random);
    let sign_in = SignIn {
        client_id: client.id,
        redirect_uri: redirect_uri.into(),
        client_state,
        code_challenge: challenge,
        scopes,
        encrypted_verifier: oauth.0.cipher.encrypt(&secret::random())?,
    };
    let (state_hash, browser_hash) = (secret::hash(&state), secret::hash(&browser));
    let key = SignInKey { state_hash: &state_hash, browser_hash: &browser_hash };
    oauth.0.store.start_sign_in(key, &sign_in, SIGN_IN_LIFETIME).await?;

    let mut response = page::consent(&client, &sign_in, &state);
    let cookie = HeaderValue::try_from(new_cookie(oauth, &browser)).map_err(anyhow::Error::from)?;
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(response)
}

/// The PKCE challenge and the scopes of an acceptable request.
fn check(
    oauth: &OAuth,
    client: &OAuthClient,
    parameters: &Parameters,
) -> Result<(String, Vec<String>), OAuthError> {
    let get = |name| parameters.get(name).map(String::as_str);
    if get("response_type") != Some("code") {
        return Err(OAuthError::new("unsupported_response_type", "response_type must be code"));
    }
    let challenge = get("code_challenge").filter(|text| {
        let is_url_safe = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        text.len() == CHALLENGE_LENGTH && text.chars().all(is_url_safe)
    });
    let (Some(challenge), Some("S256")) = (challenge, get("code_challenge_method")) else {
        let description = "a code_challenge with the method S256 is required";
        return Err(OAuthError::new("invalid_request", description));
    };
    if let Some(resource) = get("resource")
        && !is_this_server(oauth, resource)
    {
        return Err(OAuthError::new("invalid_target", "resource is not this server"));
    }
    let scopes = clients::scopes(get("scope"), &client.scopes)
        .map_err(|reason| OAuthError::new("invalid_scope", reason))?;
    Ok((challenge.to_owned(), scopes))
}

/// Some clients add a query or a slash.
fn is_this_server(oauth: &OAuth, resource: &str) -> bool {
    let normalized = |text: &str| {
        let mut url = Url::parse(text).ok()?;
        url.set_query(None);
        url.set_fragment(None);
        Some(url.as_str().trim_end_matches('/').to_owned())
    };
    let requested = normalized(resource);
    requested.is_some()
        && (requested == normalized(&oauth.resource())
            || requested == normalized(&oauth.0.base_url))
}

// -- consent --

/// The user's decision.
pub async fn consent(State(oauth): State<OAuth>, headers: HeaderMap, body: String) -> Response {
    let form: Parameters = form_urlencoded::parse(body.as_bytes()).into_owned().collect();
    decide(&oauth, &headers, &form).await.unwrap_or_else(IntoResponse::into_response)
}

async fn decide(
    oauth: &OAuth,
    headers: &HeaderMap,
    form: &Parameters,
) -> Result<Response, Problem> {
    let (state, browser) = continued(oauth, headers, form)?;
    let (state_hash, browser_hash) = (secret::hash(state), secret::hash(&browser));
    let key = SignInKey { state_hash: &state_hash, browser_hash: &browser_hash };
    if form.get("decision").map(String::as_str) != Some("allow") {
        let sign_in = oauth.0.store.deny_sign_in(key).await?.ok_or(expired())?;
        let error = OAuthError::new("access_denied", "the user did not allow access");
        return send_back(&sign_in, Err(&error));
    }
    let sign_in = oauth.0.store.approve_sign_in(key).await?.ok_or(expired())?;
    let verifier = oauth.0.cipher.decrypt(&sign_in.encrypted_verifier)?;
    let challenge = secret::challenge(&verifier);
    Ok(redirect(&oauth.0.upstream.sign_in_url(state, &sign_in.scopes, &challenge)))
}

fn expired() -> Problem {
    Problem(StatusCode::BAD_REQUEST, EXPIRED.into())
}

/// The secrets of a sign-in that this browser continues.
fn continued<'a>(
    oauth: &OAuth,
    headers: &HeaderMap,
    parameters: &'a Parameters,
) -> Result<(&'a str, String), Problem> {
    let state = parameters.get("state").ok_or(expired())?;
    let browser = browser_cookie(oauth, headers).ok_or(expired())?;
    Ok((state, browser))
}

// -- end --

/// The identity provider sends the user back here.
pub async fn callback(
    State(oauth): State<OAuth>,
    headers: HeaderMap,
    Query(parameters): Query<Parameters>,
) -> Response {
    finish(&oauth, &headers, &parameters).await.unwrap_or_else(IntoResponse::into_response)
}

async fn finish(
    oauth: &OAuth,
    headers: &HeaderMap,
    parameters: &Parameters,
) -> Result<Response, Problem> {
    let (state, browser) = continued(oauth, headers, parameters)?;
    let (state_hash, browser_hash) = (secret::hash(state), secret::hash(&browser));
    let key = SignInKey { state_hash: &state_hash, browser_hash: &browser_hash };
    let sign_in = oauth.0.store.finish_sign_in(key).await?.ok_or(expired())?;
    let Some(code) = parameters.get("code") else {
        let reason = parameters.get("error").map_or("no reason given", String::as_str);
        tracing::warn!(reason, "the identity provider ended a sign-in");
        let error = OAuthError::new("access_denied", "the identity provider ended the sign-in");
        return send_back(&sign_in, Err(&error));
    };
    let verifier = oauth.0.cipher.decrypt(&sign_in.encrypted_verifier)?;
    match oauth.0.upstream.exchange(code, &verifier).await {
        Ok(tokens) => {
            let code = add_grant(oauth, &sign_in, tokens).await?;
            send_back(&sign_in, Ok(&code))
        }
        Err(error) => {
            tracing::error!(%error, "cannot complete a sign-in");
            send_back(&sign_in, Err(&told(&error)))
        }
    }
}

fn told(error: &UpstreamError) -> OAuthError {
    match error {
        UpstreamError::Refused(_) => {
            OAuthError::new("access_denied", "the identity provider refused the sign-in")
        }
        UpstreamError::Unavailable(_) => OAuthError::unavailable(),
    }
}

/// Keep the tokens, and return the code with which the client collects its own.
async fn add_grant(
    oauth: &OAuth,
    sign_in: &SignIn,
    tokens: UpstreamTokens,
) -> anyhow::Result<String> {
    let cipher = &oauth.0.cipher;
    let refresh_token = tokens.refresh_token.map(|token| cipher.encrypt(&token)).transpose()?;
    let grant = Grant {
        id: Uuid::new_v4(),
        client_id: sign_in.client_id,
        redirect_uri: sign_in.redirect_uri.clone(),
        code_challenge: sign_in.code_challenge.clone(),
        scopes: tokens.scopes.unwrap_or_else(|| sign_in.scopes.clone()),
        encrypted_access_token: cipher.encrypt(&tokens.access_token)?,
        encrypted_refresh_token: refresh_token,
        access_expires_at: tokens.expires_at,
    };
    let code = secret::random();
    let token = NewToken {
        kind: TokenKind::Code,
        hash: &secret::hash(&code),
        expires_at: Utc::now() + CODE_LIFETIME,
    };
    oauth.0.store.add_grant(&grant, token).await?;
    Ok(code)
}

fn send_back(sign_in: &SignIn, result: Result<&str, &OAuthError>) -> Result<Response, Problem> {
    let mut url = Url::parse(&sign_in.redirect_uri).map_err(anyhow::Error::from)?;
    let state = sign_in.client_state.as_deref();
    match result {
        Ok(code) => {
            url.query_pairs_mut().append_pair("code", code);
            append_state(&mut url, state);
            Ok(redirect(url.as_str()))
        }
        Err(error) => Ok(send_back_error(url, state, error)),
    }
}

fn send_back_error(mut url: Url, state: Option<&str>, error: &OAuthError) -> Response {
    url.query_pairs_mut()
        .append_pair("error", error.code)
        .append_pair("error_description", &error.description);
    append_state(&mut url, state);
    redirect(url.as_str())
}

fn append_state(url: &mut Url, state: Option<&str>) {
    if let Some(state) = state {
        url.query_pairs_mut().append_pair("state", state);
    }
}

fn redirect(url: &str) -> Response {
    let headers = [
        (header::LOCATION, url),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    (StatusCode::SEE_OTHER, headers).into_response()
}

// -- cookie --

/// The `__Host-` prefix keeps other subdomains from setting the cookie.
fn cookie_name(oauth: &OAuth) -> &'static str {
    if is_https(oauth) { "__Host-mnemosyne-sign-in" } else { "mnemosyne-sign-in" }
}

fn is_https(oauth: &OAuth) -> bool {
    oauth.0.base_url.starts_with("https://")
}

fn new_cookie(oauth: &OAuth, value: &str) -> String {
    let name = cookie_name(oauth);
    let seconds = SIGN_IN_LIFETIME.as_secs();
    let secure = if is_https(oauth) { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Lax{secure}")
}

/// Shared by all sign-ins that are in progress in one browser.
fn browser_cookie(oauth: &OAuth, headers: &HeaderMap) -> Option<String> {
    let name = cookie_name(oauth);
    let cookies = headers.get_all(header::COOKIE).iter().filter_map(|value| value.to_str().ok());
    cookies
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find(|(found, value)| *found == name && value.len() == CHALLENGE_LENGTH)
        .map(|(_, value)| value.to_owned())
}
