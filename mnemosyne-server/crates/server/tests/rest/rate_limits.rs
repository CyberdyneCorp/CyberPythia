use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use mnemosyne_core::testing::repository;
use serde_json::json;

use super::{Api, NO_TOKEN, Reply, USER};

const HEALTH: &str = "/api/v1/health";

async fn health_from(api: &Api, forwarded: Option<&str>, peer: &str) -> Reply {
    let mut request = Request::get(HEALTH);
    if let Some(forwarded) = forwarded {
        request = request.header("x-forwarded-for", forwarded);
    }
    let mut request = request.body(Body::empty()).unwrap();
    request.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    api.send(request).await
}

#[tokio::test(start_paused = true)]
async fn a_used_up_limit_answers_429_until_the_window_ends() {
    let api = Api::with(&[("RATE_LIMIT_HEALTH", "2/minute")]);
    api.get(NO_TOKEN, HEALTH).await.ok(200);
    api.get(NO_TOKEN, HEALTH).await.ok(200);
    tokio::time::advance(Duration::from_secs(20)).await;
    let refused = api.get(NO_TOKEN, HEALTH).await;
    assert_eq!(refused.headers["retry-after"], "41");
    let message = refused.error(429, "rate_limited");
    assert_eq!(message, "rate limit exceeded: 2 per 1 minute");
    tokio::time::advance(Duration::from_secs(41)).await;
    api.get(NO_TOKEN, HEALTH).await.ok(200);
}

#[tokio::test]
async fn limits_can_be_disabled() {
    let api = Api::with(&[("RATE_LIMIT_HEALTH", "1/minute"), ("RATE_LIMIT_ENABLED", "false")]);
    for _ in 0..3 {
        api.get(NO_TOKEN, HEALTH).await.ok(200);
    }
}

#[tokio::test]
async fn authenticated_callers_have_limits_of_their_own() {
    let api = Api::with(&[("RATE_LIMIT_DEFAULT", "1/minute")]);
    api.get(USER, "/api/v1/repos").await.ok(200);
    api.get(USER, "/api/v1/repos").await.error(429, "rate_limited");
    api.get("other-user", "/api/v1/repos").await.ok(200);
    api.get(USER, "/api/v1/intelligence/portfolio").await.ok(200);
}

#[tokio::test]
async fn made_up_credentials_share_the_limit_of_their_address() {
    let api = Api::with(&[("RATE_LIMIT_DEFAULT", "2/minute")]);
    api.get("made-up-1", "/api/v1/repos").await.error(401, "unauthenticated");
    api.get("made-up-2", "/api/v1/repos").await.error(401, "unauthenticated");
    let checked = api.test.store.tables().audit.len();
    api.get("made-up-3", "/api/v1/repos").await.error(429, "rate_limited");
    assert_eq!(api.test.store.tables().audit.len(), checked, "refused before checking the token");
}

#[tokio::test]
async fn routes_with_a_language_model_have_a_stricter_limit() {
    let api = Api::with(&[("RATE_LIMIT_LLM", "1/minute")]);
    let id = api.add(repository("cyberdyne/a")).id;
    let question = json!({ "question": "what is this?", "query": "what is this?" });
    for route in ["ask", "context-pack", "feature-document", "search"] {
        let path = format!("/api/v1/repos/{id}/{route}");
        api.post(USER, &path, question.clone()).await.ok(200);
        api.post(USER, &path, question.clone()).await.error(429, "rate_limited");
    }
    let code = format!("/api/v1/repos/{id}/code-search");
    api.post(USER, &code, question.clone()).await.error(409, "source_not_indexed");
    api.post(USER, &code, question).await.error(429, "rate_limited");
    let search = "/api/v1/intelligence/search?query=x";
    api.get(USER, search).await.ok(200);
    api.get(USER, search).await.error(429, "rate_limited");
}

#[tokio::test]
async fn webhooks_are_limited_by_address() {
    let api = Api::with(&[("RATE_LIMIT_WEBHOOK", "1/minute")]);
    let path = "/api/v1/webhooks/github";
    assert_eq!(api.post(NO_TOKEN, path, json!({})).await.status, 401);
    api.post(NO_TOKEN, path, json!({})).await.error(429, "rate_limited");
}

/// Whether two requests count for the same client.
async fn share_a_limit(
    hops: &str,
    first: (Option<&str>, &str),
    second: (Option<&str>, &str),
) -> bool {
    let limits = [("RATE_LIMIT_HEALTH", "1/minute"), ("RATE_LIMIT_TRUSTED_PROXY_HOPS", hops)];
    let api = Api::with(&limits);
    assert_eq!(health_from(&api, first.0, first.1).await.status, 200);
    health_from(&api, second.0, second.1).await.status == 429
}

#[tokio::test]
async fn the_client_address_is_the_one_the_trusted_proxy_saw() {
    const PROXY: &str = "10.0.0.1:1";
    // The proxy appends the address it saw. Entries to the left are sent by the client.
    let forged = (Some("6.6.6.6, 1.1.1.1"), PROXY);
    assert!(share_a_limit("1", (Some("1.1.1.1"), PROXY), forged).await);
    assert!(!share_a_limit("1", (Some("1.1.1.1"), PROXY), (Some("2.2.2.2"), PROXY)).await);
    // Two proxies.
    let through_two = (Some("6.6.6.6, 1.1.1.1, 10.0.0.2"), PROXY);
    assert!(share_a_limit("2", (Some("1.1.1.1, 10.0.0.3"), PROXY), through_two).await);
    assert!(share_a_limit("2", (Some("1.1.1.1"), PROXY), through_two).await);
    // Without a trusted proxy the header means nothing.
    let same_peer = (Some("2.2.2.2"), "9.9.9.9:2");
    assert!(share_a_limit("0", (Some("1.1.1.1"), "9.9.9.9:1"), same_peer).await);
    assert!(!share_a_limit("0", (None, "9.9.9.9:1"), (None, "8.8.8.8:1")).await);
    // Without the header, the peer is the client.
    assert!(share_a_limit("1", (None, "9.9.9.9:1"), (None, "9.9.9.9:2")).await);
}
