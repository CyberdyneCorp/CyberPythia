//! The daily run.

use mnemosyne_core::app::EnqueueSummary;
use mnemosyne_core::domain::entities::{Issue, Repository};
use mnemosyne_core::domain::enums::IndexingMode;
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::ports::Job;
use mnemosyne_core::testing::{TestApp, days_ago, issue, repository, repository_data};
use uuid::Uuid;

use crate::{add, add_history};

/// Repositories with a queued sync and its delay, in order.
fn queued(t: &TestApp) -> Vec<(Uuid, f64)> {
    let tables = t.store.tables();
    let jobs = tables.jobs.iter();
    jobs.filter_map(|(job, delay)| match job {
        Job::SyncRepository { repository_id, .. } => Some((*repository_id, *delay)),
        Job::DeleteConnection { .. } => None,
    })
    .collect()
}

fn synced(t: &TestApp, name: &str, days: i64) -> Uuid {
    add(t, Repository { last_synced_at: Some(days_ago(days)), ..repository(name) }).id
}

fn disable_organization(t: &TestApp, login: &str) {
    t.store.tables().organizations.insert(login.to_owned(), false);
}

// -- queueing syncs --------------------------------------------------------------------

#[tokio::test]
async fn the_least_recently_synced_go_first() {
    unrestricted(async {
        let t = TestApp::with_settings(|s| s.scheduled_sync_stagger_seconds = 5.0);
        let recent = synced(&t, "cyberdyne/recent", 1);
        let old = synced(&t, "cyberdyne/old", 9);
        let never = Repository { last_synced_at: None, ..repository("cyberdyne/z") };
        let never = add(&t, never).id;
        add(&t, Repository { enabled: false, ..repository("cyberdyne/disabled") });
        let summary = t.app.scheduled_sync().await.unwrap();
        assert_eq!(summary, EnqueueSummary { enqueued: 3, skipped: 0, failed: 0 });
        assert_eq!(queued(&t), [(never, 0.0), (old, 5.0), (recent, 10.0)]);
        let by_scheduler = |by: &Option<String>| by.as_deref() == Some("scheduler");
        assert!(t.store.tables().sync_jobs.iter().all(|j| by_scheduler(&j.triggered_by)));
    })
    .await;
}

#[tokio::test]
async fn the_limit_leaves_the_rest_for_the_next_run() {
    unrestricted(async {
        let t = TestApp::with_settings(|s| s.scheduled_sync_max_repos_per_run = 2);
        let ids = [4, 3, 2, 1].map(|days| synced(&t, &format!("cyberdyne/r{days}"), days));
        assert_eq!(t.app.scheduled_sync().await.unwrap().enqueued, 2);
        assert_eq!(queued(&t), [(ids[0], 0.0), (ids[1], 0.0)]);
    })
    .await;
}

#[tokio::test]
async fn disabled_organizations_are_skipped() {
    unrestricted(async {
        let t = TestApp::default();
        add(&t, repository("aminitech/x"));
        let known = add(&t, repository("cyberdyne/y")).id;
        let unknown = add(&t, repository("epicgames/z")).id;
        disable_organization(&t, "aminitech");
        t.store.tables().organizations.insert("cyberdyne".to_owned(), true);
        let summary = t.app.scheduled_sync().await.unwrap();
        assert_eq!(summary, EnqueueSummary { enqueued: 2, skipped: 1, failed: 0 });
        let mut ids: Vec<Uuid> = queued(&t).into_iter().map(|(id, _)| id).collect();
        ids.sort();
        let mut expected = [known, unknown];
        expected.sort();
        assert_eq!(ids, expected);
    })
    .await;
}

#[tokio::test]
async fn one_repository_does_not_stop_the_others() {
    unrestricted(async {
        let t = TestApp::default();
        let running = synced(&t, "cyberdyne/a", 3);
        let broken = synced(&t, "cyberdyne/b", 2);
        let fine = synced(&t, "cyberdyne/c", 1);
        t.store.tables().syncing.insert(running);
        t.store.tables().broken_queue_for.insert(broken);
        let summary = t.app.scheduled_sync().await.unwrap();
        assert_eq!(summary, EnqueueSummary { enqueued: 1, skipped: 1, failed: 1 });
        assert_eq!(queued(&t), [(fine, 0.0)]);
    })
    .await;
}

#[tokio::test]
async fn nothing_enabled_means_nothing_queued() {
    unrestricted(async {
        let t = TestApp::default();
        add(&t, Repository { enabled: false, ..repository("cyberdyne/c") });
        assert_eq!(t.app.scheduled_sync().await.unwrap(), EnqueueSummary::default());
    })
    .await;
}

// -- discovery -------------------------------------------------------------------------

async fn discovering(t: &TestApp, names: &[&str]) {
    t.app.connect_token("ghp_secret_ab12").await.unwrap();
    t.github.script().repositories =
        (1..).zip(names).map(|(id, name)| repository_data(id, name)).collect();
}

fn stored(t: &TestApp, name: &str) -> Repository {
    let tables = t.store.tables();
    tables.repositories.iter().find(|r| r.full_name.as_str() == name).unwrap().clone()
}

#[tokio::test]
async fn new_repositories_are_enabled() {
    unrestricted(async {
        let t = TestApp::default();
        discovering(&t, &["cyberdyne/known", "cyberdyne/new"]).await;
        // Disabled by an admin: must stay so.
        add(&t, Repository { github_id: 1, enabled: false, ..repository("cyberdyne/known") });
        let summary = t.app.scheduled_discovery().await.unwrap();
        assert_eq!((summary.discovered, summary.newly_enabled), (2, 1));
        assert!(!stored(&t, "cyberdyne/known").enabled);
        let new = stored(&t, "cyberdyne/new");
        assert!(new.enabled && new.indexing_mode == IndexingMode::ProjectIntelligence);
    })
    .await;
}

#[tokio::test]
async fn archived_and_disabled_are_not_enabled() {
    unrestricted(async {
        let t = TestApp::default();
        discovering(&t, &["cyberdyne/archived", "aminitech/new"]).await;
        t.github.script().repositories[0].archived = true;
        disable_organization(&t, "aminitech");
        let summary = t.app.scheduled_discovery().await.unwrap();
        assert_eq!((summary.newly_enabled, summary.skipped_archived), (0, 1));
        assert!(t.store.tables().repositories.iter().all(|r| !r.enabled));
    })
    .await;
}

#[tokio::test]
async fn enabling_can_be_turned_off() {
    unrestricted(async {
        let t = TestApp::with_settings(|s| s.auto_enable_new_repos = false);
        discovering(&t, &["cyberdyne/new"]).await;
        let summary = t.app.scheduled_discovery().await.unwrap();
        assert_eq!((summary.discovered, summary.newly_enabled), (1, 0));
        assert!(!stored(&t, "cyberdyne/new").enabled);
    })
    .await;
}

#[tokio::test]
async fn a_broken_connection_does_not_stop_the_others() {
    unrestricted(async {
        let t = TestApp::default();
        discovering(&t, &["cyberdyne/new"]).await;
        let mut broken = t.store.tables().connections[0].clone();
        broken.id = Uuid::new_v4();
        broken.owner = "a-broken-one".to_owned();
        broken.encrypted_token = None;
        t.store.tables().connections.push(broken);
        assert_eq!(t.app.scheduled_discovery().await.unwrap().newly_enabled, 1);
    })
    .await;
}

// -- the whole run ---------------------------------------------------------------------

#[tokio::test]
async fn the_daily_run_records_what_it_did() {
    unrestricted(async {
        let t = TestApp::with_settings(|s| s.history_retention_days = 30);
        discovering(&t, &["cyberdyne/new"]).await;
        let old = add(&t, repository("cyberdyne/old")).id;
        add_history(&t, old, &[(1, 1), (2, 2)]); // Older than the retention.
        let updated_at = Some(days_ago(60));
        t.store.tables().issues = vec![Issue { updated_at, ..issue(old, 1) }];
        t.app.run_daily().await.unwrap();

        let tables = t.store.tables();
        let run = &tables.sync_runs[0];
        assert_eq!((run.trigger.as_str(), run.discovered, run.newly_enabled), ("scheduler", 2, 1));
        assert_eq!((run.enqueued, run.skipped, run.failed), (2, 0, 0));
        assert_eq!(tables.readiness_history.len(), 2);
        assert!(tables.metrics_history.is_empty());
        let sent = t.notifier.sent();
        assert_eq!((sent.len(), &sent[0]["organization"]), (1, &"cyberdyne".into()));
    })
    .await;
}

#[tokio::test]
async fn an_uneventful_digest_is_not_sent() {
    unrestricted(async {
        let t = TestApp::with_settings(|s| s.scheduled_discovery_enabled = false);
        add(&t, repository("cyberdyne/a"));
        t.store.tables().organizations.insert("cyberdyne".to_owned(), true);
        let summary = t.app.run_daily().await.unwrap();
        assert_eq!((summary.discovery.discovered, summary.sync.enqueued), (0, 1));
        assert!(t.notifier.sent().is_empty());
    })
    .await;
}
