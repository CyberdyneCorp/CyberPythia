//! Tests of the server for the web app.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, Response, StatusCode};
use mnemosyne_server::config::Settings;
use mnemosyne_server::web::{self, Files};
use tower::ServiceExt;

const PAGE: &str = "<html><script>theme()</script><script src=\"/a.js\"></script>\
    <script type=\"module\">start()</script></html>";

fn files() -> Files {
    let script = "console.log('a script that is long enough to be compressed')".repeat(9);
    [
        ("index.html", PAGE.to_owned()),
        ("favicon.svg", "<svg/>".to_owned()),
        ("_app/env.js", "export const env={}".to_owned()),
        ("_app/immutable/entry/app.js", script),
    ]
    .map(|(path, content)| (path.to_owned(), content.into_bytes().into()))
    .into()
}

fn build(variables: &[(&str, &str)]) -> anyhow::Result<Router> {
    let variables = variables.iter().map(|(name, value)| (name.to_string(), value.to_string()));
    let settings = Settings::from_values(variables.collect::<HashMap<_, _>>())?;
    web::router(files(), &settings.web)
}

fn site() -> Router {
    build(&[
        ("PUBLIC_API_BASE_URL", "https://api.example.com/base"),
        ("PUBLIC_AUTH_ISSUER", "https://auth.example.com/realms/one"),
        ("PUBLIC_AUTH_CLIENT_ID", "client</script>"),
        ("TOKEN_ENCRYPTION_KEY", "very-secret"),
    ])
    .unwrap()
}

async fn send(method: &str, path: &str, headers: &[(&str, &str)]) -> Response<Body> {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    site().oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
}

async fn text(response: Response<Body>) -> String {
    String::from_utf8(to_bytes(response.into_body(), usize::MAX).await.unwrap().into()).unwrap()
}

fn header<'a>(response: &'a Response<Body>, name: &str) -> &'a str {
    response.headers().get(name).map_or("", |value| value.to_str().unwrap())
}

#[tokio::test]
async fn every_page_is_the_app() {
    for path in ["/", "/index.html", "/repos/123?tab=docs", "/auth/callback?code=x&state=y.z"] {
        let response = send("GET", path, &[]).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(header(&response, "content-type"), "text/html; charset=utf-8");
        assert_eq!(header(&response, "cache-control"), "no-cache");
        assert_eq!(text(response).await, PAGE);
    }
}

#[tokio::test]
async fn files_have_their_type_and_can_be_cached() {
    let icon = send("GET", "/favicon.svg", &[]).await;
    assert_eq!(header(&icon, "content-type"), "image/svg+xml");
    assert_eq!(header(&icon, "cache-control"), "no-cache");

    let script = send("GET", "/_app/immutable/entry/app.js", &[]).await;
    assert_eq!(header(&script, "content-type"), "text/javascript; charset=utf-8");
    assert_eq!(header(&script, "cache-control"), "public, max-age=31536000, immutable");

    let tag = header(&icon, "etag");
    let again = send("GET", "/favicon.svg", &[("if-none-match", &format!("\"x\", {tag}"))]).await;
    assert_eq!((again.status(), text(again).await.as_str()), (StatusCode::NOT_MODIFIED, ""));
}

#[tokio::test]
async fn text_is_compressed_when_the_browser_can_read_it() {
    let path = "/_app/immutable/entry/app.js";
    let compressed = send("GET", path, &[("accept-encoding", "gzip")]).await;
    assert_eq!(header(&compressed, "content-encoding"), "gzip");
    assert_eq!(header(&send("GET", path, &[]).await, "content-encoding"), "");
}

#[tokio::test]
async fn a_missing_part_of_the_app_is_not_the_page() {
    let response = send("GET", "/_app/immutable/entry/old.js", &[]).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(header(&response, "x-content-type-options"), "nosniff");
}

#[tokio::test]
async fn only_reading_is_possible() {
    assert_eq!(send("POST", "/", &[]).await.status(), StatusCode::METHOD_NOT_ALLOWED);
    let head = send("HEAD", "/", &[]).await;
    assert_eq!((head.status(), text(head).await.as_str()), (StatusCode::OK, ""));
}

#[tokio::test]
async fn the_app_gets_the_public_settings_of_the_server() {
    let response = send("GET", "/_app/env.js", &[]).await;
    assert_eq!(header(&response, "cache-control"), "no-cache");
    assert_eq!(
        text(response).await,
        "export const env={\"PUBLIC_API_BASE_URL\":\"https://api.example.com/base\",\
         \"PUBLIC_AUTH_ISSUER\":\"https://auth.example.com/realms/one\",\
         \"PUBLIC_AUTH_CLIENT_ID\":\"client</script>\",\
         \"PUBLIC_REQUIRED_ENTITLEMENT\":\"mnemosyne\"}"
    );
}

#[tokio::test]
async fn every_response_has_the_security_headers() {
    for path in ["/", "/favicon.svg", "/_app/env.js", "/_app/missing.js"] {
        let response = send("GET", path, &[]).await;
        assert_eq!(header(&response, "x-frame-options"), "DENY", "{path}");
        assert_eq!(header(&response, "x-content-type-options"), "nosniff");
        assert_eq!(header(&response, "referrer-policy"), "strict-origin-when-cross-origin");
        assert!(header(&response, "strict-transport-security").starts_with("max-age=31536000"));
        assert!(header(&response, "content-security-policy").contains("default-src 'self'"));
    }
}

#[tokio::test]
async fn the_policy_allows_only_the_scripts_of_the_page_and_the_known_servers() {
    let response = send("GET", "/", &[]).await;
    let policy = header(&response, "content-security-policy");
    let directives: HashMap<_, _> =
        policy.split("; ").map(|directive| directive.split_once(' ').unwrap()).collect();
    // `printf 'theme()' | openssl dgst -sha256 -binary | base64`, and the same for `start()`.
    assert_eq!(
        directives["script-src"],
        "'self' 'sha256-Rfr3GgHZFiXm+TmNr+li+0sZ4J9FGllo8jsXcJF5XZ8=' 'sha256-DIm7WJS6ZKDYe5qFLPy+h4JFI9Bol5QmYC57mt3Fb00='"
    );
    assert_eq!(
        directives["connect-src"],
        "'self' https://api.example.com https://auth.example.com"
    );
    assert_eq!(directives["frame-src"], "'self' https://auth.example.com");
    for (name, value) in [
        ("object-src", "'none'"),
        ("base-uri", "'none'"),
        ("frame-ancestors", "'self'"),
        ("form-action", "'self'"),
    ] {
        assert_eq!(directives[name], value);
    }
}

#[test]
fn settings_that_would_break_the_policy_are_refused() {
    for url in ["", "api.example.com", "data:text/plain,x"] {
        let result =
            build(&[("PUBLIC_AUTH_ISSUER", "https://a.example"), ("PUBLIC_API_BASE_URL", url)]);
        // An empty value means the API of this server.
        assert_eq!(result.is_ok(), url.is_empty(), "{url}");
    }
}

#[test]
fn a_binary_without_the_app_says_so() {
    let settings = Settings::from_values(HashMap::new()).unwrap();
    let error = web::router(Files::new(), &settings.web).unwrap_err();
    assert_eq!(error.to_string(), "this binary was built without the web app");
}
