use axum::body::Body;
use axum::http::Request;
use mnemosyne_core::domain::webhooks::signature;
use mnemosyne_core::testing::repository;
use serde_json::{Value, json};

use super::{ADMIN, Api, NO_TOKEN, Reply};

const PATH: &str = "/api/v1/webhooks/github";
const SECRET: &str = "whsec";

/// An API with a GitHub App installation 99.
async fn connected(variables: &[(&str, &str)]) -> Api {
    let api = Api::with(variables);
    let app = json!({
        "app_id": "1",
        "installation_id": "99",
        "private_key": "-".repeat(40),
        "webhook_secret": SECRET,
    });
    api.post(ADMIN, "/api/v1/github/app/connect", app).await.ok(201);
    api
}

async fn deliver(api: &Api, body: &str, signature: Option<&str>) -> Reply {
    let mut request = Request::post(PATH)
        .header("x-github-event", "push")
        .header("x-github-delivery", "delivery-1");
    if let Some(signature) = signature {
        request = request.header("x-hub-signature-256", signature);
    }
    api.send(request.body(Body::from(body.to_owned())).unwrap()).await
}

fn push() -> Value {
    json!({ "installation": { "id": 99 }, "repository": { "full_name": "cyberdyne/a" } })
}

#[tokio::test]
async fn a_signed_push_starts_a_sync() {
    let api = connected(&[]).await;
    api.add(repository("cyberdyne/a"));
    let body = push().to_string();
    let reply = deliver(&api, &body, Some(&signature(SECRET, body.as_bytes()))).await;
    assert_eq!((reply.status.as_u16(), reply.text.as_str()), (200, "processed"));
    assert_eq!(api.test.store.tables().jobs.len(), 1);

    let deliveries = api.get(ADMIN, "/api/v1/admin/webhook-deliveries").await.ok(200);
    assert_eq!(deliveries[0]["delivery_id"], "delivery-1");
    assert_eq!(deliveries[0]["repository_full_name"], "cyberdyne/a");
    assert!(deliveries[0]["received_at"].as_str().unwrap().ends_with('Z'));
}

#[tokio::test]
async fn deliveries_without_a_valid_signature_are_refused() {
    let api = connected(&[]).await;
    api.add(repository("cyberdyne/a"));
    let body = push().to_string();
    let unknown_installation = json!({ "installation": { "id": 1 } }).to_string();
    let signed = |body: &str| signature(SECRET, body.as_bytes());
    for (body, signature) in [
        (body.as_str(), None),
        (body.as_str(), Some("sha256=deadbeef".to_owned())),
        (body.as_str(), Some(signed("another body"))),
        (unknown_installation.as_str(), Some(signed(&unknown_installation))),
        ("{}", Some(signed("{}"))),
        ("[1]", Some(signed("[1]"))),
        ("", Some(signed(""))),
    ] {
        let reply = deliver(&api, body, signature.as_deref()).await;
        assert_eq!((reply.status.as_u16(), reply.text.as_str()), (401, "invalid signature"));
    }
    assert!(api.test.store.tables().jobs.is_empty());
}

#[tokio::test]
async fn invalid_json_is_refused() {
    let reply = deliver(&Api::new(), "{", None).await;
    assert_eq!((reply.status.as_u16(), reply.text.as_str()), (400, "invalid JSON"));
}

#[tokio::test]
async fn large_payloads_are_refused_before_anything_else() {
    let api = connected(&[("WEBHOOK_MAX_BODY_BYTES", "100")]).await;
    // Not JSON: a parser would answer 400.
    assert_eq!(deliver(&api, &"x".repeat(101), None).await.status, 413);
    assert_eq!(deliver(&api, &"x".repeat(100), None).await.status, 400);
    let declared = Request::post(PATH).header("content-length", "101").body(Body::empty());
    assert_eq!(api.send(declared.unwrap()).await.status, 413);
}

#[tokio::test]
async fn a_failure_while_processing_is_accepted_so_that_github_does_not_disable_the_hook() {
    let api = connected(&[]).await;
    let repo = api.add(repository("cyberdyne/a"));
    api.test.store.tables().broken_queue_for.insert(repo.id);
    let body = push().to_string();
    let reply = deliver(&api, &body, Some(&signature(SECRET, body.as_bytes()))).await;
    assert_eq!((reply.status.as_u16(), reply.text.as_str()), (202, "accepted"));
}

#[tokio::test]
async fn the_receiver_accepts_only_post() {
    Api::new().get(NO_TOKEN, PATH).await.error(405, "method_not_allowed");
}

#[tokio::test]
async fn an_installation_cannot_affect_the_repositories_of_others() {
    let api = connected(&[]).await;
    let other = api.add(repository("other/a"));
    let own = api.add(repository("cyberdyne/a"));
    for (name, outcome) in [("other/a", "ignored"), ("cyberdyne/a", "processed")] {
        let body = json!({
            "action": "deleted",
            "installation": { "id": 99 },
            "repository": { "full_name": name },
        })
        .to_string();
        let request = Request::post(PATH)
            .header("x-github-event", "repository")
            .header("x-github-delivery", name)
            .header("x-hub-signature-256", signature(SECRET, body.as_bytes()))
            .body(Body::from(body))
            .unwrap();
        assert_eq!(api.send(request).await.text, outcome, "{name}");
    }
    let is_enabled =
        |id| api.test.store.tables().repositories.iter().any(|r| r.id == id && r.enabled);
    assert!(is_enabled(other.id));
    assert!(!is_enabled(own.id));
}
