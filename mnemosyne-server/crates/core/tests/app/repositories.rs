use mnemosyne_core::app::{EnqueueSummary, Selection};
use mnemosyne_core::domain::entities::Repository;
use mnemosyne_core::domain::enums::{IndexingMode, SyncStatus};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::ports::Job;
use mnemosyne_core::testing::{TestApp, repository, repository_data};
use uuid::Uuid;

use crate::{add, assert_refused};

const ENABLE: Selection = Selection { enabled: true, mode: None };
const DISABLE: Selection = Selection { enabled: false, mode: None };
const ENABLE_CODE: Selection = Selection { enabled: true, mode: Some(IndexingMode::CodeMetadata) };

async fn connected(names: &[&str]) -> (TestApp, Uuid) {
    let t = TestApp::default();
    t.github.script().repositories =
        (1..).zip(names).map(|(id, name)| repository_data(id, name)).collect();
    let id = t.app.connect_token("ghp_secret_ab12").await.unwrap().id;
    (t, id)
}

fn names(repositories: &[Repository]) -> Vec<&str> {
    repositories.iter().map(|r| r.full_name.as_str()).collect()
}

#[tokio::test]
async fn discovery_enables_nothing() {
    unrestricted(async {
        let (t, connection) = connected(&["cyberdyne/b", "cyberdyne/a"]).await;
        let found = t.app.discover(connection).await.unwrap();
        assert_eq!(names(&found), ["cyberdyne/a", "cyberdyne/b"]);
        assert!(found.iter().all(|r| !r.enabled && r.connection_id == connection));
        assert!(t.store.tables().jobs.is_empty());
    })
    .await;
}

#[tokio::test]
async fn discovery_records_organizations() {
    unrestricted(async {
        let (t, connection) = connected(&["cyberdyne/a", "aminitech/b", "cyberdyne/c"]).await;
        t.store.tables().organizations.insert("aminitech".to_owned(), false);
        t.app.discover(connection).await.unwrap();
        let expected = [("aminitech".to_owned(), false), ("cyberdyne".to_owned(), true)];
        assert_eq!(t.store.tables().organizations, expected.into());
    })
    .await;
}

#[tokio::test]
async fn discovering_again_keeps_selections() {
    unrestricted(async {
        let (t, connection) = connected(&["cyberdyne/a"]).await;
        let id = t.app.discover(connection).await.unwrap()[0].id;
        t.app.select_repository(id, ENABLE_CODE).await.unwrap();
        t.github.script().repositories[0].full_name = "cyberdyne/renamed".to_owned();
        let again = t.app.discover(connection).await.unwrap();
        assert_eq!((again.len(), again[0].id), (1, id));
        assert_eq!(again[0].full_name.as_str(), "cyberdyne/renamed");
        assert!(again[0].enabled && again[0].indexing_mode == IndexingMode::CodeMetadata);
    })
    .await;
}

#[tokio::test]
async fn discovery_requires_a_connection() {
    let t = TestApp::default();
    assert_refused!(t.app.discover(Uuid::new_v4()).await, UnknownResource);
}

#[tokio::test]
async fn an_app_discovers_through_its_installation() {
    unrestricted(async {
        let t = TestApp::default();
        t.github.script().no_user_endpoints = true;
        t.github.script().installation_repositories = vec![repository_data(1, "cyberdyne/a")];
        let id = t.app.connect_app("app1", "inst1", "pem", "secret").await.unwrap().id;
        assert_eq!(names(&t.app.discover(id).await.unwrap()), ["cyberdyne/a"]);
    })
    .await;
}

#[tokio::test]
async fn lists_by_organization_and_selection() {
    unrestricted(async {
        let t = TestApp::default();
        add(&t, repository("cyberdyne/a"));
        add(&t, Repository { enabled: false, ..repository("aminitech/b") });
        let all = t.app.list_repositories(false, None).await.unwrap();
        assert_eq!(names(&all), ["aminitech/b", "cyberdyne/a"]);
        let enabled = t.app.list_repositories(true, None).await.unwrap();
        assert_eq!(names(&enabled), ["cyberdyne/a"]);
        let one = t.app.list_repositories(false, Some("CyberDyne")).await.unwrap();
        assert_eq!(names(&one), ["cyberdyne/a"]);
    })
    .await;
}

#[tokio::test]
async fn selecting_keeps_the_mode_unless_given() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, Repository { enabled: false, ..repository("cyberdyne/a") }).id;
        let enabled = t.app.select_repository(id, ENABLE).await.unwrap();
        assert_eq!(enabled.indexing_mode, IndexingMode::ProjectIntelligence);
        assert!(enabled.enabled);
        let changed = t.app.select_repository(id, ENABLE_CODE).await.unwrap();
        assert_eq!(changed.indexing_mode, IndexingMode::CodeMetadata);
        assert!(!t.app.select_repository(id, DISABLE).await.unwrap().enabled);
        assert_refused!(t.app.select_repository(Uuid::new_v4(), ENABLE).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn selects_many_at_once() {
    unrestricted(async {
        let t = TestApp::default();
        let mut ids = ["cyberdyne/a", "cyberdyne/b", "aminitech/c"]
            .map(|name| add(&t, Repository { enabled: false, ..repository(name) }).id)
            .to_vec();
        ids.push(Uuid::new_v4()); // Unknown ids are ignored.
        assert_eq!(t.app.select_repositories(&ids, ENABLE_CODE).await.unwrap(), 3);
        let enabled = t.app.list_repositories(true, None).await.unwrap();
        assert!(enabled.iter().all(|r| r.indexing_mode == IndexingMode::CodeMetadata));
        assert_eq!(enabled.len(), 3);

        assert_eq!(t.app.select_organization("CyberDyne", DISABLE).await.unwrap(), 2);
        let enabled = t.app.list_repositories(true, None).await.unwrap();
        assert_eq!(names(&enabled), ["aminitech/c"]);
    })
    .await;
}

#[tokio::test]
async fn a_sync_is_planned_and_queued() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/a")).id;
        let job = t.app.trigger_sync(id, "admin-1", 0.0).await.unwrap();
        assert_eq!(job.status, SyncStatus::Pending);
        assert_eq!(job.triggered_by.as_deref(), Some("admin-1"));
        assert_eq!(job.steps.len(), 7);
        let queued = Job::SyncRepository { repository_id: id, job_id: job.id };
        assert_eq!(t.store.tables().jobs, [(queued, 0.0)]);
        assert_eq!(t.app.sync_status(id).await.unwrap().unwrap().id, job.id);
    })
    .await;
}

#[tokio::test]
async fn a_second_sync_is_refused() {
    unrestricted(async {
        let t = TestApp::default();
        let queued = add(&t, repository("cyberdyne/a")).id;
        t.app.trigger_sync(queued, "admin-1", 0.0).await.unwrap();
        assert_refused!(t.app.trigger_sync(queued, "admin-1", 0.0).await, SyncAlreadyRunning);

        let locked = add(&t, repository("cyberdyne/b")).id;
        t.store.tables().syncing.insert(locked);
        assert_refused!(t.app.trigger_sync(locked, "admin-1", 0.0).await, SyncAlreadyRunning);
    })
    .await;
}

#[tokio::test]
async fn a_disabled_repository_is_not_synced() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, Repository { enabled: false, ..repository("cyberdyne/a") }).id;
        assert_refused!(t.app.trigger_sync(id, "admin-1", 0.0).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn syncing_everything_skips_running_and_disabled_repositories() {
    unrestricted(async {
        let t = TestApp::default();
        let running = add(&t, repository("cyberdyne/a")).id;
        add(&t, repository("cyberdyne/b"));
        add(&t, Repository { enabled: false, ..repository("cyberdyne/c") });
        add(&t, repository("aminitech/d"));
        t.store.tables().syncing.insert(running);
        let summary = t.app.sync_all("admin-1", Some("CyberDyne"), 0.0).await.unwrap();
        assert_eq!(summary, EnqueueSummary { enqueued: 1, skipped: 1, failed: 0 });
        assert_eq!(t.store.tables().jobs.len(), 1);
    })
    .await;
}
