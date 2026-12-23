use std::collections::BTreeSet;

use mnemosyne_core::app::{MemoryOwner, NewMemory};
use mnemosyne_core::domain::entities::Repository;
use mnemosyne_core::domain::org_scope::{unrestricted, with_scope};
use mnemosyne_core::ports::MemoryFilter;
use mnemosyne_core::testing::{TestApp, repository};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{add, assert_refused, pluck};

const EVERYTHING: MemoryFilter<'_> = MemoryFilter { kind: None, query: None, limit: 50 };
const REPOSITORY: MemoryOwner<'_> = MemoryOwner::Repository("victim-org/a");
const ORGANIZATION: MemoryOwner<'_> = MemoryOwner::Organization("victim-org");

fn note(content: &str) -> NewMemory<'_> {
    NewMemory { content, kind: "note", author: "agent-1" }
}

fn id(memory: &Value) -> Uuid {
    memory["id"].as_str().unwrap().parse().unwrap()
}

fn acme() -> Option<BTreeSet<String>> {
    Some(BTreeSet::from(["acme".to_owned()]))
}

fn test_app() -> TestApp {
    let t = TestApp::default();
    add(&t, repository("victim-org/a"));
    t
}

#[tokio::test]
async fn remembers_and_recalls_by_repository() {
    unrestricted(async {
        let t = test_app();
        let new = NewMemory { kind: " convention ", ..note("  use uv, not pip  ") };
        let created = t.app.remember(REPOSITORY, new).await.unwrap();
        assert_eq!(
            (&created["kind"], &created["content"]),
            (&json!("convention"), &json!("use uv, not pip"))
        );
        let recalled = t.app.recall(REPOSITORY, EVERYTHING).await.unwrap();
        assert_eq!(recalled, json!({ "full_name": "victim-org/a", "memories": [created] }));
    })
    .await;
}

#[tokio::test]
async fn a_blank_kind_becomes_a_note() {
    unrestricted(async {
        let t = test_app();
        let new = NewMemory { kind: " ", ..note("x") };
        assert_eq!(t.app.remember(ORGANIZATION, new).await.unwrap()["kind"], "note");
    })
    .await;
}

#[tokio::test]
async fn recall_filters_by_kind_and_text() {
    unrestricted(async {
        let t = test_app();
        t.app.remember(REPOSITORY, note("deploy via Coolify")).await.unwrap();
        let decision = NewMemory { kind: "decision", ..note("chose pgvector") };
        t.app.remember(REPOSITORY, decision).await.unwrap();
        let by_kind = MemoryFilter { kind: Some("decision"), ..EVERYTHING };
        let found = t.app.recall(REPOSITORY, by_kind).await.unwrap();
        assert_eq!(pluck(&found["memories"], "content"), json!(["chose pgvector"]));
        let by_text = MemoryFilter { query: Some("coolify"), ..EVERYTHING };
        let found = t.app.recall(REPOSITORY, by_text).await.unwrap();
        assert_eq!(pluck(&found["memories"], "content"), json!(["deploy via Coolify"]));
    })
    .await;
}

#[tokio::test]
async fn a_repository_that_is_not_indexed_has_no_memory() {
    unrestricted(async {
        let t = TestApp::default();
        add(&t, Repository { enabled: false, ..repository("victim-org/a") });
        assert_refused!(t.app.remember(REPOSITORY, note("x")).await, UnknownResource);
        assert_refused!(t.app.recall(REPOSITORY, EVERYTHING).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn organization_memories_can_be_forgotten() {
    unrestricted(async {
        let t = test_app();
        let created = t.app.remember(ORGANIZATION, note("org convention")).await.unwrap();
        assert!(t.app.forget(id(&created)).await.unwrap());
        let recalled = t.app.recall(ORGANIZATION, EVERYTHING).await.unwrap();
        assert_eq!(recalled, json!({ "organization": "victim-org", "memories": [] }));
        assert!(!t.app.forget(Uuid::new_v4()).await.unwrap());
    })
    .await;
}

#[tokio::test]
async fn other_organizations_are_out_of_reach() {
    let t = test_app();
    let owned = unrestricted(async {
        [
            t.app.remember(ORGANIZATION, note("secret")).await.unwrap(),
            t.app.remember(REPOSITORY, note("secret")).await.unwrap(),
        ]
    })
    .await;
    with_scope(acme(), async {
        for owner in [ORGANIZATION, REPOSITORY] {
            assert_refused!(t.app.recall(owner, EVERYTHING).await, UnknownResource);
            assert_refused!(t.app.remember(owner, note("x")).await, UnknownResource);
        }
        for memory in &owned {
            assert!(!t.app.forget(id(memory)).await.unwrap());
        }
    })
    .await;
    assert_eq!(t.store.tables().memories.len(), 2);
}

#[tokio::test]
async fn members_manage_their_own_organization() {
    let t = test_app();
    let owner = MemoryOwner::Organization("acme");
    with_scope(acme(), async {
        let created = t.app.remember(owner, note("ours")).await.unwrap();
        let recalled = t.app.recall(owner, EVERYTHING).await.unwrap();
        assert_eq!(pluck(&recalled["memories"], "content"), json!(["ours"]));
        assert!(t.app.forget(id(&created)).await.unwrap());
    })
    .await;
}
