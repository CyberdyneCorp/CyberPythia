//! Routing and deduplication. No test sets an organization scope: deliveries have no caller.

use mnemosyne_core::testing::{TestApp, repository_data};
use serde_json::json;

use crate::incremental_sync::{connected, event};

#[tokio::test]
async fn a_push_queues_a_sync() {
    let t = TestApp::default();
    connected(&t, true).await;
    assert_eq!(t.app.process_webhook(&event("push", None, json!({}))).await.unwrap(), "processed");
    assert_eq!(t.store.tables().jobs.len(), 1);
    // The queued sync covers a second push.
    assert_eq!(t.app.process_webhook(&event("push", None, json!({}))).await.unwrap(), "processed");
    assert_eq!(t.store.tables().jobs.len(), 1);
}

#[tokio::test]
async fn unknown_events_are_ignored() {
    let t = TestApp::default();
    connected(&t, true).await;
    let star = event("star", Some("created"), json!({}));
    assert_eq!(t.app.process_webhook(&star).await.unwrap(), "ignored");
}

#[tokio::test]
async fn a_repeated_delivery_is_processed_once() {
    let t = TestApp::default();
    connected(&t, true).await;
    let push = event("push", None, json!({}));
    assert_eq!(t.app.process_webhook(&push).await.unwrap(), "processed");
    t.store.tables().jobs.clear();
    t.store.tables().sync_jobs.clear();
    assert_eq!(t.app.process_webhook(&push).await.unwrap(), "duplicate");
    let tables = t.store.tables();
    assert!(tables.jobs.is_empty());
    assert_eq!(tables.webhook_deliveries.len(), 1);
    assert_eq!(tables.webhook_deliveries[0].outcome, "processed");
}

#[tokio::test]
async fn an_installation_event_discovers_repositories() {
    let t = TestApp::default();
    t.app.connect_app("1", "99", "PRIVATE", "whsec").await.unwrap();
    t.github.script().installation_repositories = vec![repository_data(5, "cyberdyne/new")];
    let added = event("installation_repositories", Some("added"), json!({}));
    assert_eq!(t.app.process_webhook(&added).await.unwrap(), "processed");
    assert_eq!(t.store.tables().repositories[0].full_name.as_str(), "cyberdyne/new");
}

#[tokio::test]
async fn an_unknown_installation_is_ignored() {
    let t = TestApp::default();
    let added = event("installation", Some("created"), json!({}));
    assert_eq!(t.app.process_webhook(&added).await.unwrap(), "ignored");
}
