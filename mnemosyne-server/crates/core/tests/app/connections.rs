use mnemosyne_core::AppError;
use mnemosyne_core::app::ConnectionHealth;
use mnemosyne_core::domain::entities::{GitHubConnection, Repository};
use mnemosyne_core::domain::enums::{ConnectionKind, ConnectionStatus};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::ports::Job;
use mnemosyne_core::testing::{TestApp, repository};
use serde_json::json;
use uuid::Uuid;

use crate::{add, assert_refused};

fn stored(t: &TestApp) -> GitHubConnection {
    let tables = t.store.tables();
    assert_eq!(tables.connections.len(), 1);
    tables.connections[0].clone()
}

// -- access tokens -------------------------------------------------------------------

#[tokio::test]
async fn a_token_is_stored_encrypted() {
    let t = TestApp::default();
    let view = t.app.connect_token("ghp_secret_ab12").await.unwrap();
    assert_eq!((view.owner.as_str(), view.token_hint.as_str()), ("cyberdyne", "ab12"));
    assert_eq!(view.permissions, ["contents", "issues", "metadata", "pull_requests"]);
    assert!(!format!("{view:?}").contains("ghp_secret"));
    assert_eq!(stored(&t).encrypted_token.unwrap(), b"enc:ghp_secret_ab12");
}

#[tokio::test]
async fn a_token_without_permissions_is_not_stored() {
    let t = TestApp::default();
    t.github.script().account.permissions = vec!["contents".to_owned(), "metadata".to_owned()];
    let error = t.app.connect_token("ghp_x").await.unwrap_err();
    assert!(
        matches!(&error, AppError::MissingPermissions(m) if *m == ["issues", "pull_requests"]),
        "{error}"
    );
    assert!(t.store.tables().connections.is_empty());
}

#[tokio::test]
async fn an_invalid_token_is_not_stored() {
    let t = TestApp::default();
    t.github.script().unauthorized = true;
    assert_refused!(t.app.connect_token("ghp_bad").await, InvalidCredential);
    assert!(t.store.tables().connections.is_empty());
}

#[tokio::test]
async fn connecting_the_same_owner_again_replaces_the_token() {
    let t = TestApp::default();
    let first = t.app.connect_token("ghp_old_1111").await.unwrap();
    let created_at = stored(&t).created_at;
    let second = t.app.connect_token("ghp_new_2222").await.unwrap();
    let stored = stored(&t);
    assert_eq!(first.id, second.id);
    assert_eq!(stored.encrypted_token.unwrap(), b"enc:ghp_new_2222");
    assert_eq!((stored.token_hint.as_str(), stored.created_at), ("2222", created_at));
}

#[tokio::test]
async fn testing_a_connection_tracks_its_status() {
    let t = TestApp::default();
    let id = t.app.connect_token("ghp_secret_ab12").await.unwrap().id;
    let health = t.app.test_connection(id).await.unwrap();
    let ConnectionHealth::Working { rate_limit, .. } = health else { panic!("{health:?}") };
    assert_eq!(rate_limit["remaining"], 4999);

    t.github.script().unauthorized = true;
    assert_eq!(t.app.test_connection(id).await.unwrap(), ConnectionHealth::Broken);
    assert_eq!(stored(&t).status, ConnectionStatus::Broken);

    t.github.script().unauthorized = false;
    let health = t.app.test_connection(id).await.unwrap();
    assert!(matches!(health, ConnectionHealth::Working { status: ConnectionStatus::Active, .. }));
    assert_eq!(stored(&t).status, ConnectionStatus::Active);
}

#[tokio::test]
async fn unknown_connections_are_refused() {
    unrestricted(async {
        let t = TestApp::default();
        assert_refused!(t.app.test_connection(Uuid::new_v4()).await, UnknownResource);
        assert_refused!(t.app.begin_delete_connection(Uuid::new_v4()).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn deleting_a_connection_is_queued() {
    unrestricted(async {
        let t = TestApp::default();
        let id = t.app.connect_token("ghp_secret_ab12").await.unwrap().id;
        for name in ["cyberdyne/a", "cyberdyne/b", "cyberdyne/c"] {
            add(&t, Repository { connection_id: id, ..repository(name) });
        }
        add(&t, repository("cyberdyne/other"));
        assert_eq!(t.app.list_connections().await.unwrap()[0].repository_count, 3);
        assert_eq!(t.app.begin_delete_connection(id).await.unwrap(), 3);
        assert_eq!(stored(&t).status, ConnectionStatus::Deleting);
        let job = Job::DeleteConnection { connection_id: id };
        assert_eq!(t.store.tables().jobs, [(job, 0.0)]);
    })
    .await;
}

// -- GitHub Apps ---------------------------------------------------------------------

#[tokio::test]
async fn an_app_is_stored_encrypted() {
    let t = TestApp::default();
    let view = t.app.connect_app("12345", "99", "PRIVATE", "whsec").await.unwrap();
    assert_eq!(view.kind, ConnectionKind::GitHubApp);
    assert_eq!(view.installation_id.as_deref(), Some("99"));
    let shown = format!("{view:?}");
    assert!(!shown.contains("PRIVATE") && !shown.contains("whsec"));

    let stored = stored(&t);
    assert_eq!(stored.encrypted_private_key.unwrap(), b"enc:PRIVATE");
    assert_eq!(stored.encrypted_webhook_secret.unwrap(), b"enc:whsec");
    assert_eq!(stored.encrypted_token, None);
}

#[tokio::test]
async fn an_app_with_unusable_credentials_is_not_stored() {
    let t = TestApp::default();
    for blank in ["", "   "] {
        let result = t.app.connect_app("12345", "99", "PRIVATE", blank).await;
        assert_refused!(result, InvalidCredential);
    }
    t.github.script().app_fails = true;
    let result = t.app.connect_app("12345", "99", "bad", "whsec").await;
    assert_refused!(result, InvalidCredential);
    assert!(t.store.tables().connections.is_empty());
}

#[tokio::test]
async fn testing_an_app_issues_a_token() {
    let t = TestApp::default();
    let id = t.app.connect_app("12345", "99", "PRIVATE", "whsec").await.unwrap().id;
    let health = t.app.test_connection(id).await.unwrap();
    assert!(matches!(health, ConnectionHealth::Working { .. }));
    t.github.script().app_fails = true;
    assert_eq!(t.app.test_connection(id).await.unwrap(), ConnectionHealth::Broken);
}

#[tokio::test]
async fn webhook_secrets_are_found_by_installation() {
    let t = TestApp::default();
    t.app.connect_app("12345", "77", "PRIVATE", "the-secret").await.unwrap();
    assert_eq!(t.app.webhook_secret("77").await.unwrap().as_deref(), Some("the-secret"));
    assert_eq!(t.app.webhook_secret("nope").await.unwrap(), None);
}

#[tokio::test]
async fn a_stored_blank_webhook_secret_counts_as_none() {
    let t = TestApp::default();
    t.app.connect_app("12345", "88", "PRIVATE", "whsec").await.unwrap();
    t.store.tables().connections[0].encrypted_webhook_secret = Some(b"enc: ".to_vec());
    assert_eq!(t.app.webhook_secret("88").await.unwrap(), None);
}

// -- creating an App from a manifest ---------------------------------------------------

#[tokio::test]
async fn the_manifest_describes_the_app() {
    let t = TestApp::default();
    let created = t.app.app_manifest("CyberdyneCorp", "admin-1");
    let manifest = &created.manifest;
    assert_eq!(
        manifest["default_permissions"],
        json!({
            "contents": "read", "issues": "read", "pull_requests": "read", "metadata": "read",
            "vulnerability_alerts": "read", "security_events": "read",
        })
    );
    let api = "https://api.example.ai/api/v1";
    assert_eq!(manifest["hook_attributes"]["url"], format!("{api}/webhooks/github"));
    assert_eq!(manifest["redirect_url"], format!("{api}/github/app/manifest-callback"));
    let setup_url = format!("{api}/github/app/setup?state={}", created.state);
    assert_eq!(manifest["setup_url"], setup_url);
    let github = "https://github.com/organizations/CyberdyneCorp/settings/apps/new";
    assert_eq!(created.post_url, format!("{github}?state={}", created.state));
    // GitHub refuses a manifest that lists the events it always sends.
    let events = manifest["default_events"].to_string();
    assert!(!events.contains("installation"), "{events}");
}

#[tokio::test]
async fn long_app_names_are_shortened_to_githubs_limit() {
    let t = TestApp::default();
    let created = t.app.app_manifest(&"o".repeat(39), "admin-1");
    assert_eq!(created.manifest["name"].as_str().unwrap().len(), 34);
}

#[tokio::test]
async fn an_app_becomes_active_once_installed() {
    let t = TestApp::default();
    // GitHub refuses installation tokens on user endpoints, so setup must not use them.
    t.github.script().no_user_endpoints = true;
    let state = t.app.app_manifest("cyberdyne", "admin-1").state;
    let (pending, install_url) = t.app.complete_manifest("code123", &state).await.unwrap();
    assert_eq!(pending.status, ConnectionStatus::PendingInstallation);
    assert_eq!(pending.kind, ConnectionKind::GitHubApp);
    let app_url = "https://github.com/apps/mnemosyne-cyberdyne";
    assert_eq!(install_url, format!("{app_url}/installations/new"));

    let active = t.app.complete_setup("55555", &state).await.unwrap();
    assert_eq!((active.id, active.status), (pending.id, ConnectionStatus::Active));
    assert_eq!(active.installation_id.as_deref(), Some("55555"));
    assert_eq!(active.permissions, ["contents", "issues", "metadata", "pull_requests"]);
}

#[tokio::test]
async fn a_failed_setup_leaves_the_connection_broken() {
    let t = TestApp::default();
    let state = t.app.app_manifest("cyberdyne", "admin-1").state;
    t.app.complete_manifest("code123", &state).await.unwrap();
    t.github.script().unauthorized = true;
    assert_refused!(t.app.complete_setup("55555", &state).await, InvalidCredential);
    let stored = stored(&t);
    assert_eq!((stored.status, stored.installation_id), (ConnectionStatus::Broken, None));
}

#[tokio::test]
async fn onboarding_requires_a_valid_state() {
    let t = TestApp::default();
    assert_refused!(t.app.complete_manifest("code", "tampered.state").await, InvalidState);
    assert_refused!(t.app.complete_setup("1", "tampered.state").await, InvalidState);
    let state = t.app.app_manifest("ghost-org", "admin-1").state;
    assert_refused!(t.app.complete_setup("1", &state).await, UnknownResource);
}

#[tokio::test]
async fn unusable_manifest_responses_are_refused() {
    let t = TestApp::default();
    let state = t.app.app_manifest("cyberdyne", "admin-1").state;
    t.github.script().app_fails = true;
    assert_refused!(t.app.complete_manifest("code", &state).await, InvalidCredential);
    t.github.script().app_fails = false;

    // The address becomes a redirect, so it must stay on GitHub.
    for url in ["https://evil.example/apps/x", "https://github.com.evil.example/a", "/apps/x"] {
        t.github.script().app_credentials.html_url = url.to_owned();
        assert_refused!(t.app.complete_manifest("code", &state).await, InvalidCredential);
    }
    t.github.script().app_credentials.html_url = "https://github.com/apps/x".to_owned();
    t.github.script().app_credentials.webhook_secret = String::new();
    assert_refused!(t.app.complete_manifest("code", &state).await, InvalidCredential);
    assert!(t.store.tables().connections.is_empty());
}
