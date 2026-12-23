//! Syncs of single items, as webhooks trigger them.

use mnemosyne_core::domain::entities::Repository;
use mnemosyne_core::domain::webhooks::WebhookEvent;
use mnemosyne_core::testing::{TestApp, issue, pull_request, repository, repository_data};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::add;

pub async fn connected(t: &TestApp, enabled: bool) -> Repository {
    let connection_id = t.app.connect_app("1", "99", "PRIVATE", "whsec").await.unwrap().id;
    add(t, Repository { connection_id, enabled, ..repository("cyberdyne/a") })
}

pub fn event(event: &str, action: Option<&str>, payload: Value) -> WebhookEvent {
    WebhookEvent {
        delivery_id: Uuid::new_v4().to_string(),
        event: event.to_owned(),
        action: action.map(str::to_owned),
        installation_id: Some("99".to_owned()),
        repository_full_name: Some("cyberdyne/a".to_owned()),
        payload,
    }
}

fn issue_event(number: i64) -> WebhookEvent {
    event("issues", Some("opened"), json!({ "issue": { "number": number } }))
}

#[tokio::test]
async fn an_issue_event_updates_the_issue_and_metrics() {
    let t = TestApp::default();
    let repo = connected(&t, true).await;
    t.github.script().issues = vec![issue(Uuid::nil(), 42), issue(Uuid::nil(), 43)];
    assert_eq!(t.app.process_webhook(&issue_event(42)).await.unwrap(), "processed");
    let tables = t.store.tables();
    assert_eq!(tables.issues.len(), 1);
    assert_eq!((tables.issues[0].number, tables.issues[0].repository_id), (42, repo.id));
    assert_eq!(tables.metrics[&repo.id].summary["open_issues"], 1);
}

#[tokio::test]
async fn an_issue_that_is_a_pull_request_is_stored_as_one() {
    let t = TestApp::default();
    connected(&t, true).await;
    t.github.script().pull_requests = vec![pull_request(Uuid::nil(), 7)];
    assert_eq!(t.app.process_webhook(&issue_event(7)).await.unwrap(), "processed");
    let tables = t.store.tables();
    assert_eq!((tables.issues.len(), tables.pull_requests.len()), (0, 1));
}

#[tokio::test]
async fn a_pull_request_event_updates_the_pull_request_and_metrics() {
    let t = TestApp::default();
    let repo = connected(&t, true).await;
    t.github.script().pull_requests = vec![pull_request(Uuid::nil(), 61)];
    let payload = json!({ "pull_request": { "number": 61 } });
    let event = event("pull_request", Some("closed"), payload);
    assert_eq!(t.app.process_webhook(&event).await.unwrap(), "processed");
    let tables = t.store.tables();
    assert_eq!(tables.pull_requests[0].reviewers, ["carol"]);
    assert_eq!(tables.metrics[&repo.id].summary["merged_prs"], 1);
}

#[tokio::test]
async fn items_missing_on_github_are_ignored() {
    let t = TestApp::default();
    connected(&t, true).await;
    assert_eq!(t.app.process_webhook(&issue_event(1)).await.unwrap(), "ignored");
}

#[tokio::test]
async fn repositories_that_are_not_indexed_are_ignored() {
    let t = TestApp::default();
    t.github.script().issues = vec![issue(Uuid::nil(), 42)];
    assert_eq!(t.app.process_webhook(&issue_event(42)).await.unwrap(), "ignored");
    connected(&t, false).await;
    assert_eq!(t.app.process_webhook(&issue_event(42)).await.unwrap(), "ignored");
    assert!(t.store.tables().issues.is_empty());
}

#[tokio::test]
async fn a_repository_event_updates_metadata() {
    let t = TestApp::default();
    let repo = connected(&t, true).await;
    let mut data = repository_data(1, "cyberdyne/a");
    data.description = Some("new".to_owned());
    data.archived = true;
    t.github.script().repositories = vec![data];
    let event = event("repository", Some("edited"), json!({}));
    assert_eq!(t.app.process_webhook(&event).await.unwrap(), "processed");
    let stored = t.store.tables().repositories[0].clone();
    assert_eq!((stored.id, stored.description.as_deref()), (repo.id, Some("new")));
    assert!(stored.archived && stored.enabled);
}

#[tokio::test]
async fn a_deleted_repository_is_no_longer_indexed() {
    let t = TestApp::default();
    connected(&t, true).await;
    let event = event("repository", Some("deleted"), json!({}));
    assert_eq!(t.app.process_webhook(&event).await.unwrap(), "processed");
    assert!(!t.store.tables().repositories[0].enabled);
}
