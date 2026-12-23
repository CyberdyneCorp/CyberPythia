use std::collections::HashSet;

use chrono::{Days, NaiveDate, Utc};
use mnemosyne_core::domain::entities::{
    AgentMemory, ApiKey, AuditRecord, ContextPack, ContextPackContent, DocRef, GitHubConnection,
    Issue, MetricsSnapshot, Milestone, OpenSpecChange, PullRequest, ReadinessSnapshot, Repository,
    SourceChunk, SyncJob, SyncRun, WebhookDelivery, now,
};
use mnemosyne_core::domain::enums::{
    ChunkType, ConnectionKind, ConnectionStatus, IndexingMode, IssueState, OpenSpecStatus,
    SyncStatus, SyncStep,
};
use mnemosyne_core::domain::org_scope::{unrestricted, with_scope};
use mnemosyne_core::ports::{
    ApiKeyStore, AuditStore, ConnectionStore, ContextPackStore, DocumentStore, FileStore,
    IssueStore, MemoryFilter, MemoryStore, MetricsHistoryStore, MetricsStore, MilestoneStore,
    OpenSpecStore, OrganizationStore, PullRequestStore, ReadinessHistoryStore, RepositoryStore,
    SourceChunkStore, StoredMetrics, SyncJobStore, SyncRunStore, WebhookDeliveryStore,
    WorkItemFilter,
};
use mnemosyne_core::testing::{days_ago, issue, pull_request};
use mnemosyne_postgres::PgStore;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{add_repository, connection, document, file};

// -- connections and repositories --------------------------------------------------------

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn connections_round_trip(pool: PgPool) {
    let store: &dyn ConnectionStore = &PgStore::new(pool);
    let mut token = connection("cyberdyne");
    let app = GitHubConnection {
        kind: ConnectionKind::GitHubApp,
        encrypted_token: None,
        app_id: Some("12345".to_owned()),
        installation_id: Some("99".to_owned()),
        encrypted_private_key: Some(b"key".to_vec()),
        encrypted_webhook_secret: Some(b"secret".to_vec()),
        ..connection("acme")
    };
    store.save(&token).await.unwrap();
    store.save(&app).await.unwrap();
    assert_eq!(store.get_by_owner("cyberdyne").await.unwrap(), Some(token.clone()));
    assert_eq!(store.get_by_owner("Cyberdyne").await.unwrap(), None);

    token.status = ConnectionStatus::Broken;
    store.save(&token).await.unwrap();
    assert_eq!(store.list_all().await.unwrap(), [app, token.clone()]);
    store.delete(token.id).await.unwrap();
    assert_eq!(store.get(token.id).await.unwrap(), None);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn deleting_a_connection_deletes_what_it_indexed(pool: PgPool) {
    let store = PgStore::new(pool);
    let repository = add_repository(&store, "acme/a").await;
    let doc = document(repository.id, "README.md");
    DocumentStore::save(&store, &doc).await.unwrap();
    ConnectionStore::delete(&store, repository.connection_id).await.unwrap();
    assert_eq!(DocumentStore::get(&store, doc.id).await.unwrap(), None);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_rediscovered_repository_keeps_its_id(pool: PgPool) {
    let store = PgStore::new(pool);
    let first = add_repository(&store, "acme/old-name").await;
    let again = Repository {
        id: Uuid::new_v4(),
        full_name: "acme/new-name".to_owned().try_into().unwrap(),
        ..first.clone()
    };
    unrestricted(async {
        let store: &dyn RepositoryStore = &store;
        store.save(&again).await.unwrap();
        let expected = Repository { id: first.id, ..again };
        assert_eq!(store.list_all(false).await.unwrap(), std::slice::from_ref(&expected));
        assert_eq!(store.get_by_full_name("acme/new-name").await.unwrap(), Some(expected));
        assert_eq!(store.get_by_full_name("acme/old-name").await.unwrap(), None);
    })
    .await;
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn repositories_outside_the_scope_are_absent(pool: PgPool) {
    let store = PgStore::new(pool);
    let b = add_repository(&store, "Acme/b").await;
    let a = add_repository(&store, "acme/A").await;
    let hidden = add_repository(&store, "other/c").await;
    let mut disabled = add_repository(&store, "acme/disabled").await;
    disabled.enabled = false;
    let store: &dyn RepositoryStore = &store;
    unrestricted(store.save(&disabled)).await.unwrap();

    with_scope(Some(["acme".to_owned()].into()), async {
        assert_eq!(store.list_all(true).await.unwrap(), [a, b.clone()]);
        assert_eq!(store.list_all(false).await.unwrap().len(), 3);
        assert_eq!(store.get(b.id).await.unwrap(), Some(b));
        assert_eq!(store.get(hidden.id).await.unwrap(), None);
        assert_eq!(store.get_by_full_name("other/c").await.unwrap(), None);
    })
    .await;
    assert_eq!(store.list_all(false).await.unwrap(), [], "no scope means no access");
}

// -- documents ---------------------------------------------------------------------------

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn documents_are_matched_by_path(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn DocumentStore = &store;
    let first = document(id, "README.md");
    store.save(&first).await.unwrap();
    let mut update = document(id, "README.md");
    update.content = Some("v2".to_owned());
    store.save(&update).await.unwrap();
    update.id = first.id;
    assert_eq!(store.get_by_path(id, "README.md").await.unwrap(), Some(update.clone()));

    store.save(&document(id, "docs/old.md")).await.unwrap();
    let paths = async || -> Vec<String> {
        let listed = store.list_without_content(id).await.unwrap();
        assert!(listed.iter().all(|d| d.content.is_none()));
        listed.into_iter().map(|d| d.path).collect()
    };
    assert_eq!(paths().await, ["docs/old.md", "README.md"], "sorted by the database's locale");
    let seen = HashSet::from(["README.md".to_owned()]);
    assert_eq!(store.delete_missing(id, &seen).await.unwrap(), 1);
    assert_eq!(paths().await, ["README.md"]);
    assert_eq!(store.delete_missing(id, &HashSet::new()).await.unwrap(), 1);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn openspec_changes_are_matched_by_change_id(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn OpenSpecStore = &store;
    let active = OpenSpecChange {
        id: Uuid::new_v4(),
        repository_id: id,
        change_id: "add-x".to_owned(),
        path: "openspec/changes/add-x".to_owned(),
        status: OpenSpecStatus::Active,
        proposal: Some("p".to_owned()),
        design: None,
        tasks: None,
        affected_specs: vec!["auth".to_owned()],
        content_hash: "h".to_owned(),
    };
    store.save(&active).await.unwrap();
    let archived =
        OpenSpecChange { id: Uuid::new_v4(), status: OpenSpecStatus::Archived, ..active.clone() };
    store.save(&archived).await.unwrap();
    let expected = OpenSpecChange { id: active.id, ..archived };
    assert_eq!(store.list_by_repository(id).await.unwrap(), [expected]);
}

// -- issues, pull requests, milestones ---------------------------------------------------

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn issues_are_matched_by_number_and_filtered(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn IssueStore = &store;
    let with_body = Issue {
        labels: vec!["bug".to_owned()],
        body: Some("steps to reproduce".to_owned()),
        ..issue(id, 1)
    };
    let closed = Issue { state: IssueState::Closed, closed_at: Some(now()), ..issue(id, 2) };
    store.save_many(&[with_body.clone(), closed.clone()]).await.unwrap();
    let again = Issue { id: Uuid::new_v4(), title: "renamed".to_owned(), ..closed.clone() };
    store.save_many(&[again]).await.unwrap();

    let closed = Issue { title: "renamed".to_owned(), ..closed };
    let loaded = store.list(id, WorkItemFilter::WITH_BODY).await.unwrap();
    assert_eq!(loaded, [closed.clone(), with_body.clone()]);
    let bug = Issue { body: None, ..with_body };
    let all = store.list(id, WorkItemFilter::default()).await.unwrap();
    assert_eq!(all, [closed.clone(), bug.clone()]);
    assert_eq!(store.list(id, WorkItemFilter::OPEN).await.unwrap(), std::slice::from_ref(&bug));
    let labelled = WorkItemFilter { label: Some("bug"), ..Default::default() };
    assert_eq!(store.list(id, labelled).await.unwrap(), [bug]);
    assert_eq!(store.get_by_number(id, 2).await.unwrap(), Some(closed));
    assert_eq!(store.get_by_number(id, 9).await.unwrap(), None);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn pull_requests_are_matched_by_number_and_filtered(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn PullRequestStore = &store;
    let with_body = PullRequest { body: Some("why".to_owned()), ..pull_request(id, 7) };
    let other = PullRequest { author: Some("eve".to_owned()), ..pull_request(id, 8) };
    store.save_many(&[with_body.clone(), other.clone()]).await.unwrap();
    store.save_many(&[PullRequest { id: Uuid::new_v4(), ..with_body.clone() }]).await.unwrap();
    assert_eq!(store.get_by_number(id, 7).await.unwrap(), Some(with_body.clone()));
    let loaded = store.list(id, WorkItemFilter::WITH_BODY).await.unwrap();
    assert_eq!(loaded, [other.clone(), with_body.clone()]);
    let merged = PullRequest { body: None, ..with_body };

    let all = store.list(id, WorkItemFilter::default()).await.unwrap();
    assert_eq!(all, [other, merged.clone()]);
    let by_bob = WorkItemFilter { author: Some("bob"), ..Default::default() };
    assert_eq!(store.list(id, by_bob).await.unwrap(), std::slice::from_ref(&merged));
    assert_eq!(store.list(id, WorkItemFilter::OPEN).await.unwrap(), []);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn milestones_are_replaced(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn MilestoneStore = &store;
    let milestone = |number, state: &str| Milestone {
        id: Uuid::new_v4(),
        repository_id: id,
        number,
        title: format!("v{number}"),
        state: state.to_owned(),
        due_on: Some(now()),
        open_issues: 3,
        closed_issues: 1,
        updated_at: None,
    };
    store.replace_for_repository(id, &[milestone(2, "open"), milestone(1, "open")]).await.unwrap();
    store
        .replace_for_repository(id, &[milestone(1, "closed"), milestone(3, "open")])
        .await
        .unwrap();
    let listed = store.list_by_repository(id).await.unwrap();
    let states: Vec<_> = listed.iter().map(|m| (m.number, m.state.as_str())).collect();
    assert_eq!(states, [(1, "closed"), (3, "open")]);
    assert_eq!(store.list_all().await.unwrap()[&id], listed);
}

// -- files -------------------------------------------------------------------------------

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn an_unchanged_file_keeps_its_content_and_chunks(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let files: &dyn FileStore = &store;
    let chunks: &dyn SourceChunkStore = &store;
    let mut kept = file(id, "a.py", "1");
    let mut changed = file(id, "b.py", "1");
    let gone = file(id, "c.py", "1");
    files.replace_tree(id, &[kept.clone(), changed.clone(), gone.clone()]).await.unwrap();
    for file in [&mut kept, &mut changed] {
        file.content = Some("x".to_owned());
        file.content_captured = true;
        file.content_hash = Some("h".to_owned());
        files.save_content(file).await.unwrap();
        let chunk = SourceChunk {
            id: Uuid::new_v4(),
            file_id: file.id,
            repository_id: id,
            chunk_type: ChunkType::Function,
            symbol_name: Some(file.path.clone()),
            start_line: 1,
            end_line: 2,
            content: "x".to_owned(),
            content_hash: "h".to_owned(),
            embedded: false,
        };
        chunks.replace_for_file(file.id, &[chunk]).await.unwrap();
    }
    assert_eq!(files.get(kept.id).await.unwrap(), Some(kept.clone()));

    let mut kept_again = file(id, "a.py", "1");
    kept_again.is_important = true;
    kept_again.language = Some("Python".to_owned());
    let changed_again = file(id, "b.py", "2");
    files.replace_tree(id, &[changed_again.clone(), kept_again]).await.unwrap();

    kept.is_important = true;
    kept.language = Some("Python".to_owned());
    let listed = files.list_with_content(id).await.unwrap();
    assert_eq!(listed, [kept.clone(), changed_again]);
    let without_content = files.list_without_content(id).await.unwrap();
    assert!(without_content[0].content.is_none() && without_content[0].content_captured);
    let symbols = chunks.list_symbols(id, None).await.unwrap();
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].file_id, kept.id);
    assert_eq!(files.get_by_path(id, "c.py").await.unwrap(), None);
    files.replace_tree(id, &[]).await.unwrap();
    assert_eq!(files.list_without_content(id).await.unwrap(), []);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn chunks_are_replaced_and_listed_by_line(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let source = file(id, "a.py", "1");
    store.replace_tree(id, std::slice::from_ref(&source)).await.unwrap();
    let chunk = |name: &str, start_line| SourceChunk {
        id: Uuid::new_v4(),
        file_id: source.id,
        repository_id: id,
        chunk_type: ChunkType::Class,
        symbol_name: Some(name.to_owned()),
        start_line,
        end_line: start_line + 1,
        content: name.to_owned(),
        content_hash: "h".to_owned(),
        embedded: false,
    };
    let names = async |name: Option<&str>| -> Vec<Option<String>> {
        let symbols = store.list_symbols(id, name).await.unwrap();
        symbols.into_iter().map(|s| s.symbol_name).collect()
    };
    store.replace_for_file(source.id, &[chunk("old", 1)]).await.unwrap();
    store.replace_for_file(source.id, &[chunk("second", 9), chunk("first", 2)]).await.unwrap();
    assert_eq!(names(None).await, [Some("first".to_owned()), Some("second".to_owned())]);
    assert_eq!(names(Some("second")).await, [Some("second".to_owned())]);
    assert_eq!(names(Some("nope")).await, []);
    store.replace_for_file(source.id, &[]).await.unwrap();
    assert_eq!(names(None).await, []);
}

// -- syncs and organizations -------------------------------------------------------------

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn sync_jobs_are_listed_newest_first(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn SyncJobStore = &store;
    let mut jobs = Vec::new();
    for days in [3, 1, 2] {
        let mut job = SyncJob::new(id, IndexingMode::DocsOnly, Some("scheduler".to_owned()));
        job.plan();
        job.start(days_ago(days));
        job.record_step(SyncStep::Docs, Err("rate limited".to_owned()));
        job.finish(now());
        store.save(&job).await.unwrap();
        jobs.push(job);
    }
    let pending = SyncJob::new(id, IndexingMode::DocsOnly, None);
    store.save(&pending).await.unwrap();

    assert_eq!(jobs[1].status, SyncStatus::Failed);
    assert_eq!(store.get_latest(id).await.unwrap(), Some(jobs[1].clone()));
    assert_eq!(store.list_recent(2).await.unwrap(), [jobs[1].clone(), jobs[2].clone()]);
    assert_eq!(store.list_recent(10).await.unwrap().last(), Some(&pending));
    assert_eq!(store.get(pending.id).await.unwrap(), Some(pending));
    assert_eq!(store.get_latest(Uuid::new_v4()).await.unwrap(), None);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn sync_runs_are_listed_newest_first(pool: PgPool) {
    let store: &dyn SyncRunStore = &PgStore::new(pool);
    let run = |days, enqueued| SyncRun {
        id: Uuid::new_v4(),
        trigger: "scheduler".to_owned(),
        started_at: days_ago(days + 1),
        finished_at: days_ago(days),
        discovered: 345,
        newly_enabled: 2,
        skipped_archived: 107,
        enqueued,
        skipped: 1,
        failed: 3,
    };
    let (old, new) = (run(1, 100), run(0, 238));
    store.record(&old).await.unwrap();
    store.record(&new).await.unwrap();
    assert_eq!(store.list_recent(10).await.unwrap(), [new.clone(), old]);
    assert_eq!(store.list_recent(1).await.unwrap(), [new]);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn known_organizations_keep_their_setting(pool: PgPool) {
    let store: &dyn OrganizationStore = &PgStore::new(pool);
    let logins = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    store.add_missing(&logins(&["cyberdyne", "Acme", "acme2", "acme2"]), true).await.unwrap();
    let disabled = store.set_enabled("Acme", false).await.unwrap().unwrap();
    assert!(!disabled.sync_enabled);
    store.add_missing(&logins(&["Acme", "epic"]), true).await.unwrap();
    let all = store.list_all().await.unwrap();
    let all: Vec<_> = all.iter().map(|o| (o.login.as_str(), o.sync_enabled)).collect();
    assert_eq!(all, [("Acme", false), ("acme2", true), ("cyberdyne", true), ("epic", true)]);
    assert_eq!(store.set_enabled("ghost", false).await.unwrap(), None);
}

// -- metrics and history -----------------------------------------------------------------

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn metrics_are_overwritten_and_keep_float_formatting(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn MetricsStore = &store;
    let metrics = |average: f64| StoredMetrics {
        issue_metrics: json!({ "avg": average }),
        pr_metrics: json!({}),
        summary: json!({ "open_issues": 4 }),
        computed_at: now(),
    };
    store.save(id, &metrics(1.5)).await.unwrap();
    let latest = metrics(2.0);
    store.save(id, &latest).await.unwrap();
    let loaded = store.get(id).await.unwrap().unwrap();
    assert_eq!(loaded, latest);
    assert_eq!(loaded.issue_metrics.to_string(), r#"{"avg":2.0}"#);
    assert_eq!(store.list_all().await.unwrap()[&id], latest);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn metrics_history_keeps_one_snapshot_per_day(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn MetricsHistoryStore = &store;
    let today = Utc::now().date_naive();
    let snapshot = |captured_on: NaiveDate, open_issues| MetricsSnapshot {
        repository_id: id,
        captured_on,
        captured_at: now(),
        open_issues,
        closed_issues: 5,
        open_prs: 1,
        merged_prs: 2,
        median_cycle_seconds: Some(3600.0),
        health_overall: None,
    };
    let latest = snapshot(today, 25);
    let edge = snapshot(today - Days::new(365), 40);
    for s in [&snapshot(today, 30), &latest, &edge, &snapshot(today - Days::new(366), 99)] {
        store.record(s).await.unwrap();
    }
    assert_eq!(store.prune(0).await.unwrap(), 0);
    assert_eq!(store.prune(365).await.unwrap(), 1);
    assert_eq!(store.list_by_repository(id).await.unwrap(), [edge.clone(), latest.clone()]);
    assert_eq!(store.list_all().await.unwrap()[&id], [edge, latest]);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn readiness_history_keeps_one_snapshot_per_day(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn ReadinessHistoryStore = &store;
    let today = Utc::now().date_naive();
    let snapshot = |captured_on: NaiveDate, gate: &str| ReadinessSnapshot {
        repository_id: id,
        captured_on,
        captured_at: now(),
        gate: gate.to_owned(),
    };
    let latest = snapshot(today, "DONE");
    let yesterday = snapshot(today - Days::new(1), "READY");
    let old = snapshot(today - Days::new(400), "MVP");
    for s in [&snapshot(today, "MVP"), &latest, &yesterday, &old] {
        store.record(s).await.unwrap();
    }
    assert_eq!(store.prune(0).await.unwrap(), 0);
    assert_eq!(store.prune(365).await.unwrap(), 1);
    assert_eq!(store.list_by_repository(id).await.unwrap(), [yesterday.clone(), latest.clone()]);
    assert_eq!(store.list_all().await.unwrap()[&id], [yesterday, latest]);
}

// -- context packs -----------------------------------------------------------------------

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_context_pack_is_reused_until_the_next_sync(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn ContextPackStore = &store;
    let mode = IndexingMode::ProjectIntelligence;
    let synced = Some(now());
    let pack = ContextPack {
        id: Uuid::new_v4(),
        repository_id: id,
        query: "Implement OpenCL backend".to_owned(),
        mode,
        content: ContextPackContent {
            repository_summary: "summary".to_owned(),
            relevant_docs: vec![DocRef {
                path: "README.md".to_owned(),
                title: "R".to_owned(),
                doc_type: "README".to_owned(),
                score: 0.9,
                excerpt: None,
            }],
            ..Default::default()
        },
        sync_timestamp: synced,
        created_at: Some(now()),
    };
    store
        .save(&ContextPack { id: Uuid::new_v4(), created_at: None, ..pack.clone() })
        .await
        .unwrap();
    store.save(&pack).await.unwrap();
    let hit = store.find_cached(id, "  implement opencl BACKEND ", mode, synced).await.unwrap();
    assert_eq!(hit, Some(pack.clone()));
    let find =
        async |query, mode, synced| store.find_cached(id, query, mode, synced).await.unwrap();
    assert_eq!(find(&pack.query, mode, Some(days_ago(1))).await, None);
    assert_eq!(find(&pack.query, IndexingMode::DocsOnly, synced).await, None);
    assert_eq!(find("something else", mode, synced).await, None);
}

/// Rows as the Python release wrote them.
#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_context_pack_of_the_python_release_is_found(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let id = add_repository(&store, "acme/a").await.id;
    sqlx::query(
        "INSERT INTO context_packs VALUES (gen_random_uuid(), $1, 'Auth?',
             encode(sha256('auth?'), 'hex'), 'docs_only', '{\"repository_summary\": \"s\"}',
             '2026-07-10T12:00:00.012300+00:00', NULL)",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    let synced = Some("2026-07-10T12:00:00.0123Z".parse().unwrap());
    let found = store.find_cached(id, "auth?", IndexingMode::DocsOnly, synced).await.unwrap();
    assert_eq!(found.unwrap().content.repository_summary, "s");
}

// -- memories, keys, audit log, webhooks -------------------------------------------------

fn memory(content: &str, days: i64) -> AgentMemory {
    AgentMemory {
        id: Uuid::new_v4(),
        content: content.to_owned(),
        kind: "note".to_owned(),
        author: "agent".to_owned(),
        created_at: days_ago(days),
        repository_id: None,
        organization: Some("acme".to_owned()),
    }
}

const ANY: MemoryFilter<'static> = MemoryFilter { kind: None, query: None, limit: 50 };

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn memories_are_filtered_with_literal_text(pool: PgPool) {
    let store = PgStore::new(pool);
    let id = add_repository(&store, "acme/a").await.id;
    let store: &dyn MemoryStore = &store;
    let percent = memory(r"Coverage is 90% of a_b\c", 1);
    let decision = AgentMemory { kind: "decision".to_owned(), ..memory("Use 90 workers", 0) };
    let in_repository =
        AgentMemory { repository_id: Some(id), organization: None, ..memory("local", 0) };
    for m in [&percent, &decision, &in_repository] {
        store.save(m).await.unwrap();
    }
    unrestricted(async {
        let list = async |filter| store.list_for_organization("acme", filter).await.unwrap();
        assert_eq!(list(ANY).await, [decision.clone(), percent.clone()]);
        assert_eq!(list(MemoryFilter { limit: 1, ..ANY }).await, std::slice::from_ref(&decision));
        assert_eq!(list(MemoryFilter { kind: Some("decision"), ..ANY }).await, [decision]);
        for query in ["90%", "A_B", r"b\c", "coverage"] {
            let found = list(MemoryFilter { query: Some(query), ..ANY }).await;
            assert_eq!(found, std::slice::from_ref(&percent), "{query}");
        }
        assert_eq!(list(MemoryFilter { query: Some("a%b"), ..ANY }).await, []);
    })
    .await;
    assert_eq!(store.list_for_organization("acme", ANY).await.unwrap(), [], "out of scope");
    assert_eq!(
        store.list_for_repository(id, ANY).await.unwrap(),
        std::slice::from_ref(&in_repository)
    );
    assert_eq!(store.get(in_repository.id).await.unwrap(), Some(in_repository.clone()));
    assert!(store.delete(in_repository.id).await.unwrap());
    assert!(!store.delete(in_repository.id).await.unwrap());
}

fn api_key(hash: &str, days: i64, allowed: Option<&[&str]>) -> ApiKey {
    ApiKey {
        id: Uuid::new_v4(),
        label: "agent".to_owned(),
        prefix: "mnem_abc".to_owned(),
        key_hash: hash.to_owned(),
        created_by: "admin-1".to_owned(),
        created_at: days_ago(days),
        expires_at: Some(now()),
        revoked: false,
        allowed_organizations: allowed.map(|a| a.iter().map(|s| (*s).to_owned()).collect()),
    }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn api_keys_are_stored_revoked_and_deleted(pool: PgPool) {
    let store: &dyn ApiKeyStore = &PgStore::new(pool);
    let scoped = api_key("h1", 1, Some(&["cyberdyne", "acme"]));
    let open = api_key("h2", 0, None);
    let none = api_key("h3", 2, Some(&[]));
    for key in [&scoped, &open, &none] {
        store.save(key).await.unwrap();
    }
    assert_eq!(store.list_all().await.unwrap(), [open.clone(), scoped.clone(), none]);
    assert_eq!(store.get_by_hash("nope").await.unwrap(), None);
    assert!(store.revoke(scoped.id).await.unwrap());
    let revoked = ApiKey { revoked: true, ..scoped.clone() };
    assert_eq!(store.get_by_hash("h1").await.unwrap(), Some(revoked));
    assert!(store.delete(scoped.id).await.unwrap());
    assert_eq!(store.get_by_hash("h1").await.unwrap(), None);
    assert!(!store.revoke(scoped.id).await.unwrap());
    assert!(!store.delete(scoped.id).await.unwrap());
}

/// SQLAlchemy writes a missing value to a JSON column as JSON `null`, not SQL `NULL`.
#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn an_unrestricted_key_of_the_python_release_stays_unrestricted(pool: PgPool) {
    let store: &dyn ApiKeyStore = &PgStore::new(pool.clone());
    store.save(&api_key("h1", 0, Some(&["acme"]))).await.unwrap();
    sqlx::raw_sql("UPDATE api_keys SET allowed_organizations = 'null'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(store.get_by_hash("h1").await.unwrap().unwrap().allowed_organizations, None);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn the_audit_log_is_listed_newest_first(pool: PgPool) {
    let store: &dyn AuditStore = &PgStore::new(pool);
    let entry = |days, target: Option<&str>| AuditRecord {
        id: Uuid::new_v4(),
        subject: "user-1".to_owned(),
        client_id: None,
        operation: "github.connect".to_owned(),
        target: target.map(str::to_owned),
        outcome: "ok".to_owned(),
        occurred_at: days_ago(days),
    };
    let (old, new) = (entry(1, None), entry(0, Some("cyberdyne")));
    store.record(&old).await.unwrap();
    store.record(&new).await.unwrap();
    assert_eq!(store.list_recent(10).await.unwrap(), [new.clone(), old]);
    assert_eq!(store.list_recent(1).await.unwrap(), [new]);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_webhook_delivery_is_recorded_once(pool: PgPool) {
    let store: &dyn WebhookDeliveryStore = &PgStore::new(pool);
    let delivery = |delivery_id: &str, days| WebhookDelivery {
        id: Uuid::new_v4(),
        delivery_id: delivery_id.to_owned(),
        event: "issues".to_owned(),
        action: Some("opened".to_owned()),
        repository_full_name: Some("acme/a".to_owned()),
        outcome: "processed".to_owned(),
        received_at: days_ago(days),
    };
    assert!(!store.exists("d1").await.unwrap());
    let (old, new) = (delivery("d1", 1), delivery("d2", 0));
    store.record(&old).await.unwrap();
    store.record(&new).await.unwrap();
    assert!(store.exists("d1").await.unwrap());
    assert!(store.record(&delivery("d1", 0)).await.is_err());
    assert_eq!(store.list_recent(10).await.unwrap(), [new, old]);
}
