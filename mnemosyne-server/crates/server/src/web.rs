//! The web app: static files from `mnemosyne-web/build` that are embedded in the binary.
//!
//! It is a single-page app, so every path that is not a file answers with its one page.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Context;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rust_embed::RustEmbed;
use serde_json::json;
use sha2::{Digest, Sha256};
use tower_http::compression::CompressionLayer;
use url::Url;

use crate::config::Web;

const PAGE: &str = "index.html";
/// Where the app reads the settings of the server from.
const SETTINGS: &str = "_app/env.js";
/// Files whose name changes with their content.
const IMMUTABLE: &str = "_app/immutable/";

#[derive(RustEmbed)]
#[folder = "../../../mnemosyne-web/build"]
#[allow_missing = true]
struct Embedded;

/// The files of the app by their path.
pub type Files = HashMap<String, Cow<'static, [u8]>>;

/// The app that this binary was built with.
pub fn embedded() -> Files {
    let file = |path: Cow<'static, str>| Some((path.to_string(), Embedded::get(&path)?.data));
    Embedded::iter().filter_map(file).collect()
}

struct File {
    content: bytes::Bytes,
    headers: HeaderMap,
}

type Site = Arc<HashMap<String, File>>;

pub fn router(mut files: Files, settings: &Web) -> anyhow::Result<Router> {
    let page = files.get(PAGE).context("this binary was built without the web app")?;
    let policy = content_security_policy(&String::from_utf8_lossy(page), settings)?;
    files.insert(SETTINGS.to_owned(), Cow::Owned(settings_script(settings).into_bytes()));
    let site = files.into_iter().map(|(path, content)| {
        let file = File::new(&path, content);
        file.map(|file| (path, file))
    });
    let site: Site = Arc::new(site.collect::<Result<_, _>>()?);
    Ok(Router::new()
        .fallback(serve)
        .with_state(site)
        .layer(CompressionLayer::new())
        .layer(middleware::from_fn_with_state(policy, add_security_headers)))
}

impl File {
    fn new(path: &str, content: Cow<'static, [u8]>) -> anyhow::Result<Self> {
        let cache_control = if path.starts_with(IMMUTABLE) {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        // Weak, because the content can be sent compressed.
        let tag = format!("W/\"{}\"", hex::encode(&Sha256::digest(&content)[..16]));
        let headers = HeaderMap::from_iter([
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type(path))),
            (header::CACHE_CONTROL, HeaderValue::from_static(cache_control)),
            (header::ETAG, tag.try_into()?),
        ]);
        let content = match content {
            Cow::Borrowed(embedded) => bytes::Bytes::from_static(embedded),
            Cow::Owned(content) => content.into(),
        };
        Ok(Self { content, headers })
    }
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map_or("", |(_, extension)| extension) {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

async fn serve(State(site): State<Site>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if !matches!(method, Method::GET | Method::HEAD) {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET, HEAD")]).into_response();
    }
    let path = uri.path().trim_start_matches('/');
    let page = || if path.starts_with("_app/") { None } else { site.get(PAGE) };
    let Some(file) = site.get(path).or_else(page) else {
        // A file of an older version. The page instead would be run as a script.
        return StatusCode::NOT_FOUND.into_response();
    };
    if is_unchanged(&headers, &file.headers[header::ETAG]) {
        return (StatusCode::NOT_MODIFIED, file.headers.clone()).into_response();
    }
    (file.headers.clone(), file.content.clone()).into_response()
}

fn is_unchanged(request: &HeaderMap, tag: &HeaderValue) -> bool {
    let known = request.get(header::IF_NONE_MATCH).and_then(|tags| tags.to_str().ok());
    known.is_some_and(|tags| tags.split(',').any(|known| known.trim().as_bytes() == tag.as_bytes()))
}

/// The module that `$env/dynamic/public` of the app is loaded from.
fn settings_script(settings: &Web) -> String {
    let env = json!({
        "PUBLIC_API_BASE_URL": settings.api_base_url,
        "PUBLIC_AUTH_ISSUER": settings.auth_issuer,
        "PUBLIC_AUTH_CLIENT_ID": settings.auth_client_id,
        "PUBLIC_REQUIRED_ENTITLEMENT": settings.required_entitlement,
    });
    format!("export const env={env}")
}

// -- security headers --

async fn add_security_headers(
    State(policy): State<HeaderValue>,
    request: Request,
    next: Next,
) -> Response {
    let mut response = next.run(request).await;
    let fixed: [(HeaderName, &'static str); 4] = [
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
        (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000; includeSubDomains"),
    ];
    let headers = response.headers_mut();
    headers.extend(fixed.map(|(name, value)| (name, HeaderValue::from_static(value))));
    headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    response
}

/// Allows the scripts of the page by their hash, and requests to the API and the identity provider.
fn content_security_policy(page: &str, settings: &Web) -> anyhow::Result<HeaderValue> {
    let api = origin("PUBLIC_API_BASE_URL", &settings.api_base_url)?;
    let auth = origin("PUBLIC_AUTH_ISSUER", &settings.auth_issuer)?;
    let scripts: String = inline_scripts(page)
        .map(|script| format!(" 'sha256-{}'", STANDARD.encode(Sha256::digest(script))))
        .collect();
    let policy = [
        "default-src 'self'".to_owned(),
        format!("script-src 'self'{scripts}"),
        "style-src 'self' 'unsafe-inline' https://fonts.googleapis.com".to_owned(),
        "font-src 'self' https://fonts.gstatic.com".to_owned(),
        "img-src 'self' data: https:".to_owned(),
        format!("connect-src 'self' {api} {auth}"),
        // The sign-in is renewed in a hidden frame.
        format!("frame-src 'self' {auth}"),
        "object-src 'none'".to_owned(),
        "base-uri 'none'".to_owned(),
        "frame-ancestors 'self'".to_owned(),
        "form-action 'self'".to_owned(),
    ];
    Ok(policy.join("; ").try_into()?)
}

fn origin(name: &str, url: &str) -> anyhow::Result<String> {
    let origin = Url::parse(url).with_context(|| format!("{name} is not a URL"))?.origin();
    anyhow::ensure!(origin.is_tuple(), "{name} must be an http or https URL");
    Ok(origin.ascii_serialization())
}

/// The content of every script element without a source.
fn inline_scripts(page: &str) -> impl Iterator<Item = &str> {
    page.split("<script").skip(1).filter_map(|rest| {
        let (attributes, rest) = rest.split_once('>')?;
        let (script, _) = rest.split_once("</script>")?;
        (!attributes.contains("src=")).then_some(script)
    })
}
