//! API keys, audit, and the organization boundary of searches.

use std::collections::BTreeSet;

use mnemosyne_core::app::{NewApiKey, SearchKind};
use mnemosyne_core::domain::api_keys;
use mnemosyne_core::domain::entities::now;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::domain::org_scope::{unrestricted, with_scope};
use mnemosyne_core::error::AppError;
use mnemosyne_core::testing::{TestApp, repository};
use uuid::Uuid;

use crate::add;

fn key(organizations: &[&str]) -> NewApiKey {
    NewApiKey {
        label: "agent".to_owned(),
        created_by: "admin-1".to_owned(),
        allowed_organizations: organizations.iter().map(|o| (*o).to_owned()).collect(),
        ..NewApiKey::default()
    }
}

#[tokio::test]
async fn stores_only_the_hash_of_a_key() {
    let t = TestApp::default();
    let new = NewApiKey { expires_in_days: Some(30), ..key(&[]) };
    let created = unrestricted(t.app.create_api_key(new)).await.unwrap();

    let stored = t.store.tables().api_keys[0].clone();
    assert!(created.plaintext.starts_with("mnem_"));
    assert_eq!(stored.key_hash, api_keys::hash(&created.plaintext));
    assert!(created.plaintext.starts_with(&stored.prefix) && stored.prefix != created.plaintext);
    assert_eq!((stored.label.as_str(), stored.created_by.as_str()), ("agent", "admin-1"));
    assert!(stored.expires_at.unwrap() > now());
}

#[tokio::test]
async fn keys_do_not_expire_by_default() {
    let t = TestApp::default();
    for expires_in_days in [None, Some(0)] {
        let new = NewApiKey { expires_in_days, ..key(&[]) };
        assert_eq!(unrestricted(t.app.create_api_key(new)).await.unwrap().key.expires_at, None);
    }
}

#[tokio::test]
async fn an_empty_organization_list_means_every_organization() {
    let t = TestApp::default();
    let created = unrestricted(t.app.create_api_key(key(&[]))).await.unwrap();
    assert_eq!(created.key.allowed_organizations, None);
}

#[tokio::test]
async fn organizations_of_a_key_are_lowercase_and_unique() {
    let t = TestApp::default();
    let created = unrestricted(t.app.create_api_key(key(&["CyberDyne", "cyberdyne", "Amini"])))
        .await
        .unwrap();
    assert_eq!(created.key.allowed_organizations.unwrap(), ["amini", "cyberdyne"]);
}

#[tokio::test]
async fn keys_can_be_listed_revoked_and_deleted() {
    let t = TestApp::default();
    let id = unrestricted(t.app.create_api_key(key(&[]))).await.unwrap().key.id;
    unrestricted(t.app.create_api_key(key(&[]))).await.unwrap();
    let keys = &t.app.ports.api_keys;
    assert_eq!(keys.list_all().await.unwrap().len(), 2);

    assert!(keys.revoke(id).await.unwrap());
    assert!(t.store.tables().api_keys.iter().any(|k| k.id == id && k.revoked));
    assert!(keys.delete(id).await.unwrap());
    assert!(!keys.revoke(id).await.unwrap() && !keys.delete(id).await.unwrap());
    assert_eq!(keys.list_all().await.unwrap().len(), 1);
}

#[tokio::test]
async fn audit_records_the_caller() {
    let t = TestApp::default();
    let caller = CallerIdentity {
        subject: "user-1".to_owned(),
        client_id: Some("web".to_owned()),
        ..CallerIdentity::default()
    };
    t.app.record_audit(Some(&caller), "github.connect", Some("cyberdyne")).await.unwrap();
    t.app.record_denied(None, "access.GET /api/v1/repos", None).await.unwrap();

    let audit = &t.store.tables().audit;
    assert_eq!((audit[0].subject.as_str(), audit[0].outcome.as_str()), ("user-1", "ok"));
    assert_eq!(audit[0].client_id.as_deref(), Some("web"));
    assert_eq!(audit[0].operation, "github.connect");
    assert_eq!(audit[0].target.as_deref(), Some("cyberdyne"));
    assert_eq!((audit[1].subject.as_str(), audit[1].outcome.as_str()), ("anonymous", "denied"));
}

#[tokio::test]
async fn long_audit_entries_are_shortened_to_fit_the_database() {
    let t = TestApp::default();
    t.app.record_audit(None, &"é".repeat(201), Some(&"é".repeat(501))).await.unwrap();
    let audit = &t.store.tables().audit;
    assert_eq!(audit[0].operation, "é".repeat(200));
    assert_eq!(audit[0].target, Some("é".repeat(500)));
}

#[tokio::test]
async fn searches_are_limited_to_the_callers_organizations() {
    let t = TestApp::default();
    let own = add(&t, repository("acme/a"));
    add(&t, repository("other/b"));
    let scope = Some(BTreeSet::from(["acme".to_owned()]));
    with_scope(scope, async {
        for kind in [SearchKind::Documents, SearchKind::Code] {
            t.app.search_everywhere("q", kind, None, 5).await.unwrap();
        }
    })
    .await;
    assert_eq!(t.models.script().searches, [Some(vec![own.id]), Some(vec![own.id])]);
}

#[tokio::test]
async fn a_caller_without_repositories_searches_nothing() {
    let t = TestApp::default();
    add(&t, repository("other/b"));
    let scope = Some(BTreeSet::from(["acme".to_owned()]));
    with_scope(scope, async {
        t.app.search_everywhere("q", SearchKind::Documents, None, 5).await.unwrap();
    })
    .await;
    assert_eq!(t.models.script().searches, [Some(Vec::<Uuid>::new())]);
}

#[tokio::test]
async fn unrestricted_searches_cover_everything() {
    let t = TestApp::default();
    add(&t, repository("acme/a"));
    unrestricted(async {
        t.app.search_everywhere("q", SearchKind::Documents, None, 5).await.unwrap();
    })
    .await;
    assert_eq!(t.models.script().searches, [None]);
}

#[tokio::test]
async fn a_key_sees_no_more_than_its_creator() {
    let t = TestApp::default();
    let create = |organizations: &[&str]| {
        with_scope(Some(["acme".to_owned()].into()), t.app.create_api_key(key(organizations)))
    };
    for organizations in [&[][..], &["other"], &["acme", "other"]] {
        assert!(matches!(create(organizations).await, Err(AppError::InvalidArgument(_))));
    }
    assert!(create(&["Acme"]).await.is_ok());
    assert_eq!(t.store.tables().api_keys.len(), 1);
}
