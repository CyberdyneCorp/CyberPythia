use axum::http::Method;
use chrono::DateTime;
use mnemosyne_core::domain::entities::{Document, OpenSpecChange, Repository, SourceChunk, now};
use mnemosyne_core::domain::enums::{
    ChunkType, DocumentType, EmbeddingStatus, IndexingMode, IssueState, OpenSpecStatus,
    PullRequestState,
};
use mnemosyne_core::ports::{CodeMatch, DocumentMatch, StoredMetrics};
use mnemosyne_core::testing::{issue, pull_request, repository, source_file};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ADMIN, Api, Reply, USER};

fn document(repository: &Repository, path: &str) -> Document {
    Document {
        id: Uuid::new_v4(),
        repository_id: repository.id,
        path: path.to_owned(),
        kind: DocumentType::Readme,
        title: "Title".to_owned(),
        content: Some("# Content".to_owned()),
        content_hash: "h".to_owned(),
        last_commit_sha: None,
        quarantined: false,
        embedding_status: EmbeddingStatus::Embedded,
        captured_at: DateTime::from_timestamp(1_800_000_000, 0),
    }
}

fn path(repository: &Repository, rest: &str) -> String {
    format!("/api/v1/repos/{}/{rest}", repository.id)
}

fn with_code(api: &Api) -> Repository {
    let mut repository = repository("cyberdyne/code");
    repository.indexing_mode = IndexingMode::CodeContext;
    api.add(repository)
}

fn values(items: &Value, field: &str) -> Vec<Value> {
    items.as_array().unwrap().iter().map(|item| item[field].clone()).collect()
}

async fn patch(api: &Api, repository: &Repository, body: Value) -> Reply {
    let path = format!("/api/v1/repos/{}", repository.id);
    api.call(Method::PATCH, &path, ADMIN, Some(body)).await
}

// -- listing and selection -------------------------------------------------------------------

#[tokio::test]
async fn repositories_are_listed_in_pages() {
    let api = Api::new();
    for name in ["cyberdyne/c", "cyberdyne/a", "acme/b"] {
        api.add(repository(name));
    }
    let first = api.get(USER, "/api/v1/repos?page_size=2").await.ok(200);
    assert_eq!(values(&first["items"], "full_name"), ["acme/b", "cyberdyne/a"]);
    assert_eq!(first["next_page"], 2);
    let last = api.get(USER, "/api/v1/repos?page_size=2&page=2").await.ok(200);
    assert_eq!(values(&last["items"], "full_name"), ["cyberdyne/c"]);
    assert_eq!((&last["page"], &last["page_size"]), (&json!(2), &json!(2)));
    assert_eq!(last["next_page"], Value::Null);
    let beyond = format!("/api/v1/repos?page={}", i64::MAX);
    assert_eq!(api.get(USER, &beyond).await.ok(200)["items"], json!([]));
}

#[tokio::test]
async fn an_exactly_full_page_is_the_last_one() {
    let api = Api::new();
    api.add(repository("acme/a"));
    let page = api.get(USER, "/api/v1/repos?page_size=1").await.ok(200);
    assert_eq!(page["next_page"], Value::Null);
}

#[tokio::test]
async fn repositories_are_filtered_by_state_and_organization() {
    let api = Api::new();
    api.add(repository("cyberdyne/a"));
    let mut disabled = repository("acme/b");
    disabled.enabled = false;
    api.add(disabled);
    let names = async |query: &str| {
        let page = api.get(USER, &format!("/api/v1/repos?{query}")).await.ok(200);
        values(&page["items"], "full_name")
    };
    assert_eq!(names("enabled_only=true").await, ["cyberdyne/a"]);
    assert_eq!(names("organization=ACME").await, ["acme/b"]);
}

#[tokio::test]
async fn numbers_outside_their_limits_are_refused() {
    let api = Api::new();
    let id = api.add(repository("cyberdyne/a")).id;
    for path in [
        "/api/v1/repos?page=0".to_owned(),
        "/api/v1/repos?page_size=0".to_owned(),
        "/api/v1/repos?page_size=101".to_owned(),
        "/api/v1/repos?page_size=many".to_owned(),
        "/api/v1/repos/find?query=a&limit=101".to_owned(),
        "/api/v1/intelligence/search?query=x&limit=101".to_owned(),
        "/api/v1/intelligence/stale-issues?limit=101".to_owned(),
        "/api/v1/intelligence/recent-activity?limit=0".to_owned(),
        "/api/v1/intelligence/organizations/cyberdyne/memories?limit=10000".to_owned(),
        format!("/api/v1/repos/{id}/memories?limit=101"),
        format!("/api/v1/repos/{id}/issues?state=merged"),
        format!("/api/v1/repos/{id}/pull-requests?state=other"),
    ] {
        api.get(USER, &path).await.error(422, "validation_error");
    }
    api.get(USER, "/api/v1/intelligence/search?query=x&limit=100").await.ok(200);
}

#[tokio::test]
async fn repositories_are_found_by_a_vague_name() {
    let api = Api::new();
    api.add(repository("cyberdyne/skynet-core"));
    let found = api.get(USER, "/api/v1/repos/find?query=skynet").await.ok(200);
    assert_eq!(values(&found["repositories"], "full_name"), ["cyberdyne/skynet-core"]);
}

#[tokio::test]
async fn a_repository_is_selected_with_a_mode() {
    let api = Api::new();
    let mut repo = repository("cyberdyne/a");
    repo.enabled = false;
    let repo = api.add(repo);
    let body = json!({ "enabled": true, "indexing_mode": "code_context" });
    let selected = patch(&api, &repo, body).await.ok(200);
    assert_eq!(selected["enabled"], true);
    assert_eq!(selected["indexing_mode"], "code_context");
    let target = "cyberdyne/a:enabled=true,mode=code_context".to_owned();
    assert_eq!(api.last_audit(), ("repos.selection".into(), Some(target), "ok".into()));
    let invalid = json!({ "enabled": true, "indexing_mode": "everything" });
    patch(&api, &repo, invalid).await.error(422, "validation_error");
    let unknown = repository("cyberdyne/unknown");
    patch(&api, &unknown, json!({ "enabled": true })).await.error(404, "not_found");
}

#[tokio::test]
async fn several_repositories_are_selected_by_id_or_organization() {
    let api = Api::new();
    let first = api.add(repository("cyberdyne/a"));
    api.add(repository("cyberdyne/b"));
    api.add(repository("acme/c"));
    let select = async |body| api.post(ADMIN, "/api/v1/repos/selection", body).await;
    let enabled = || api.test.store.tables().repositories.iter().filter(|r| r.enabled).count();

    let by_id = json!({ "enabled": false, "repository_ids": [first.id, Uuid::new_v4()] });
    assert_eq!(select(by_id).await.ok(200), json!({ "updated": 1 }));
    assert_eq!(enabled(), 2);
    let target = "scope=2 ids,enabled=false,mode=unchanged,count=1".to_owned();
    assert_eq!(api.last_audit(), ("repos.selection_bulk".into(), Some(target), "ok".into()));

    let by_organization = json!({ "enabled": false, "organization": "Cyberdyne" });
    assert_eq!(select(by_organization).await.ok(200), json!({ "updated": 2 }));
    assert_eq!(enabled(), 1);

    let too_many: Vec<_> = (0..1001).map(|_| Uuid::new_v4()).collect();
    for body in [
        json!({ "enabled": false }),
        json!({ "enabled": false, "repository_ids": [], "organization": "" }),
        json!({ "enabled": false, "repository_ids": too_many }),
    ] {
        select(body).await.error(422, "validation_error");
    }
    assert_eq!(enabled(), 1);
}

// -- syncs -------------------------------------------------------------------------------------

#[tokio::test]
async fn a_sync_is_queued_once_and_reported() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let status = path(&repo, "sync-status");
    assert_eq!(api.get(USER, &status).await.ok(200), Value::Null);
    let job = api.post(ADMIN, &path(&repo, "sync"), json!(null)).await.ok(202);
    assert_eq!(job["status"], "pending");
    assert_eq!(api.last_audit().0, "repos.sync");
    assert_eq!(api.get(USER, &status).await.ok(200)["id"], job["id"]);

    let again = api.post(ADMIN, &path(&repo, "sync"), json!(null)).await;
    let message = again.error(409, "sync_already_running");
    assert_eq!(message, "a sync is already running for cyberdyne/a");
}

#[tokio::test]
async fn all_enabled_repositories_are_synced_optionally_of_one_organization() {
    let api = Api::new();
    api.add(repository("cyberdyne/a"));
    api.add(repository("acme/b"));
    let of_one = "/api/v1/repos/sync-all?organization=acme";
    let expected = json!({ "enqueued": 1, "skipped": 0 });
    assert_eq!(api.post(ADMIN, of_one, json!(null)).await.ok(202), expected);
    assert_eq!(api.last_audit().1.unwrap(), "acme");
    let expected = json!({ "enqueued": 1, "skipped": 1 });
    let of_all = api.post(ADMIN, "/api/v1/repos/sync-all", json!(null)).await.ok(202);
    assert_eq!(of_all, expected);
    assert_eq!(api.last_audit().1.unwrap(), "*");
}

// -- content --------------------------------------------------------------------------------------

#[tokio::test]
async fn documents_are_listed_without_content_and_read_one_by_one() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let other = api.add(repository("cyberdyne/b"));
    let doc = document(&repo, "README.md");
    api.test.store.tables().documents.push(doc.clone());
    let summary = json!({
        "id": doc.id, "path": "README.md", "type": "README", "title": "Title",
        "quarantined": false, "captured_at": "2027-01-15T08:00:00Z",
    });
    let listed = api.get(USER, &path(&repo, "docs")).await.ok(200);
    assert_eq!(listed["items"], json!([summary]));

    let read = api.get(USER, &path(&repo, &format!("docs/{}", doc.id))).await.ok(200);
    assert_eq!(read["content"], "# Content");
    assert_eq!(read["path"], "README.md");
    let through_other = path(&other, &format!("docs/{}", doc.id));
    api.get(USER, &through_other).await.error(404, "not_found");
}

#[tokio::test]
async fn openspec_changes_are_listed() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let change = OpenSpecChange {
        id: Uuid::new_v4(),
        repository_id: repo.id,
        change_id: "add-x".to_owned(),
        path: "openspec/changes/add-x".to_owned(),
        status: OpenSpecStatus::Active,
        proposal: Some("why".to_owned()),
        design: None,
        tasks: None,
        affected_specs: vec!["x".to_owned()],
        content_hash: "h".to_owned(),
    };
    api.test.store.tables().openspec.push(change);
    let expected = json!([{
        "change_id": "add-x", "path": "openspec/changes/add-x", "status": "active",
        "proposal": "why", "design": null, "tasks": null, "affected_specs": ["x"],
    }]);
    assert_eq!(api.get(USER, &path(&repo, "openspec")).await.ok(200), expected);
}

#[tokio::test]
async fn issues_are_filtered_by_state_and_label() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let mut closed = issue(repo.id, 1);
    closed.state = IssueState::Closed;
    closed.created_at = DateTime::from_timestamp(1_800_000_000, 0);
    closed.closed_at = DateTime::from_timestamp(1_800_000_060, 0);
    let mut labelled = issue(repo.id, 2);
    labelled.labels = vec!["bug".to_owned()];
    api.test.store.tables().issues.extend([closed, labelled]);
    let items = async |query: &str| {
        api.get(USER, &path(&repo, &format!("issues?{query}"))).await.ok(200)["items"].clone()
    };
    assert_eq!(values(&items("").await, "number"), [2, 1]);
    assert_eq!(values(&items("label=bug").await, "number"), [2]);
    let closed = items("state=closed").await;
    assert_eq!(values(&closed, "number"), [1]);
    assert_eq!(closed[0]["resolution_time_seconds"].to_string(), "60.0");
}

#[tokio::test]
async fn pull_requests_are_filtered_by_state_and_author() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let merged = pull_request(repo.id, 1);
    let mut by_carol = pull_request(repo.id, 2);
    by_carol.state = PullRequestState::Open;
    by_carol.author = Some("carol".to_owned());
    api.test.store.tables().pull_requests.extend([merged, by_carol]);
    let numbers = async |query: &str| {
        let page = api.get(USER, &path(&repo, &format!("pull-requests?{query}"))).await.ok(200);
        values(&page["items"], "number")
    };
    assert_eq!(numbers("state=merged").await, [1]);
    assert_eq!(numbers("author=carol").await, [2]);
}

#[tokio::test]
async fn metrics_exist_after_the_first_sync() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    api.get(USER, &path(&repo, "metrics")).await.error(404, "not_found");
    let before = api.get(USER, &path(&repo, "summary")).await.ok(200);
    assert_eq!((&before["summary"], &before["computed_at"]), (&Value::Null, &Value::Null));

    let metrics = StoredMetrics {
        issue_metrics: json!({ "open": 1 }),
        pr_metrics: json!({ "open": 2 }),
        summary: json!({ "text": "s" }),
        computed_at: DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
    };
    api.test.store.tables().metrics.insert(repo.id, metrics);
    let expected = json!({
        "issue_metrics": { "open": 1 }, "pr_metrics": { "open": 2 },
        "summary": { "text": "s" }, "computed_at": "2027-01-15T08:00:00+00:00",
    });
    assert_eq!(api.get(USER, &path(&repo, "metrics")).await.ok(200), expected);
    let after = api.get(USER, &path(&repo, "summary")).await.ok(200);
    assert_eq!(after["repository"]["full_name"], "cyberdyne/a");
    assert_eq!(after["summary"], json!({ "text": "s" }));
}

#[tokio::test]
async fn files_are_listed_100_at_a_time() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let files = (0..101).map(|n| source_file(repo.id, &format!("src/{n:03}.py")));
    api.test.store.tables().files.extend(files);
    let page = api.get(USER, &path(&repo, "files")).await.ok(200);
    assert_eq!(page["items"].as_array().unwrap().len(), 100);
    assert_eq!(page["next_page"], 2);
}

// -- memories --------------------------------------------------------------------------------------

#[tokio::test]
async fn memories_are_recorded_recalled_and_forgotten() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let memories = path(&repo, "memories");
    let stored = api.post(USER, &memories, json!({ "content": "Use tabs" })).await.ok(201);
    assert_eq!((&stored["kind"], &stored["author"]), (&json!("note"), &json!("user-1")));
    api.post(USER, &memories, json!({ "content": "x", "kind": "decision" })).await.ok(201);
    let count = async |query: &str| {
        let found = api.get(USER, &format!("{memories}?{query}")).await.ok(200);
        found["memories"].as_array().unwrap().len()
    };
    assert_eq!(count("").await, 2);
    assert_eq!(count("limit=1").await, 1);
    assert_eq!(count("kind=decision").await, 1);
    assert_eq!(count("query=TABS").await, 1);
    for body in [json!({ "content": "" }), json!({ "content": "x", "kind": "k".repeat(33) })] {
        api.post(USER, &memories, body).await.error(422, "validation_error");
    }
    let one = format!("{memories}/{}", stored["id"].as_str().unwrap());
    api.delete(USER, &one).await.ok(204);
    api.delete(USER, &one).await.error(404, "not_found");
}

// -- search and answers --------------------------------------------------------------------------------

fn readme_match(repository: &Repository) -> DocumentMatch {
    DocumentMatch {
        repository_id: repository.id,
        document_id: Uuid::new_v4(),
        path: "README.md".to_owned(),
        title: "A".to_owned(),
        doc_type: "README".to_owned(),
        excerpt: "about a".to_owned(),
        score: 0.9,
    }
}

#[tokio::test]
async fn documents_are_searched() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    api.test.models.script().document_matches = vec![readme_match(&repo); 10];
    let search = path(&repo, "search");
    let found = api.post(USER, &search, json!({ "query": "what" })).await.ok(200);
    assert_eq!(found.as_array().unwrap().len(), 8);
    let expected = json!({
        "path": "README.md", "title": "A", "doc_type": "README", "excerpt": "about a", "score": 0.9,
    });
    assert_eq!(found[0], expected);
    for body in [json!({ "query": "w" }), json!({ "query": "what", "limit": 26 })] {
        api.post(USER, &search, body).await.error(422, "validation_error");
    }
    let mut unsynced = repository("cyberdyne/b");
    unsynced.last_synced_at = None;
    let unsynced = api.add(unsynced);
    let reply = api.post(USER, &path(&unsynced, "search"), json!({ "query": "what" })).await;
    reply.error(409, "repository_not_synced");
}

#[tokio::test]
async fn questions_are_answered_with_sources() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    api.test.models.script().document_matches = vec![readme_match(&repo)];
    let answer =
        api.post(USER, &path(&repo, "ask"), json!({ "question": "what is a?" })).await.ok(200);
    assert_eq!(answer["grounded"], true);
    let source = json!({ "path": "README.md", "title": "A", "score": 0.9 });
    assert_eq!(answer["sources"], json!([source]));
    assert_eq!(api.last_audit().0, "repos.ask");
    let report = api.post(USER, &path(&repo, "feature-document"), json!(null)).await.ok(200);
    assert_eq!(report["grounded"], true);
    assert!(report["document"].as_str().unwrap().contains("citing"));
    assert_eq!(api.last_audit().0, "repos.feature_document");
}

#[tokio::test]
async fn a_context_pack_collects_everything_relevant() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    api.test.models.script().document_matches = vec![readme_match(&repo)];
    let body = json!({ "query": "how does a work" });
    let pack = api.post(USER, &path(&repo, "context-pack"), body).await.ok(200);
    assert_eq!(pack["repository_id"], json!(repo.id));
    assert_eq!(pack["mode"], "project_intelligence");
    assert_eq!(pack["relevant_docs"][0]["path"], "README.md");
    assert!(pack["created_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(api.last_audit().0, "repos.context_pack");
}

// -- source code -----------------------------------------------------------------------------------------

#[tokio::test]
async fn code_is_searched_where_it_is_indexed() {
    let api = Api::new();
    let code = with_code(&api);
    let docs_only = api.add(repository("cyberdyne/docs"));
    api.test.models.script().code_matches = vec![CodeMatch {
        repository_id: code.id,
        chunk_id: Uuid::new_v4(),
        file_id: Uuid::new_v4(),
        path: "a.py".to_owned(),
        symbol_name: Some("run".to_owned()),
        chunk_type: "function".to_owned(),
        start_line: 1,
        end_line: 9,
        excerpt: "def run()".to_owned(),
        score: 0.5,
    }];
    let body = json!({ "query": "run" });
    let found = api.post(USER, &path(&code, "code-search"), body.clone()).await.ok(200);
    let expected = json!([{
        "path": "a.py", "symbol_name": "run", "chunk_type": "function", "start_line": 1,
        "end_line": 9, "excerpt": "def run()", "score": 0.5,
    }]);
    assert_eq!(found, expected);
    let refused = api.post(USER, &path(&docs_only, "code-search"), body).await;
    refused.error(409, "source_not_indexed");
}

#[tokio::test]
async fn captured_files_are_read_and_recorded() {
    let api = Api::new();
    let repo = with_code(&api);
    let mut captured = source_file(repo.id, "a.py");
    captured.content = Some("print()".to_owned());
    captured.content_captured = true;
    let mut quarantined = source_file(repo.id, "secret.py");
    quarantined.quarantined = true;
    api.test.store.tables().files.extend([captured.clone(), quarantined.clone()]);
    let content = |id| path(&repo, &format!("files/{id}/content"));
    let read = api.get(USER, &content(captured.id)).await.ok(200);
    let expected =
        json!({ "path": "a.py", "language": null, "size_bytes": 100, "content": "print()" });
    assert_eq!(read, expected);
    let recorded = ("code.file_content".to_owned(), Some("a.py".to_owned()), "ok".to_owned());
    assert_eq!(api.last_audit(), recorded);
    let message = api.get(USER, &content(quarantined.id)).await.error(404, "not_found");
    assert!(message.contains("quarantined"), "{message}");
    let related = path(&repo, &format!("files/{}/related", captured.id));
    api.get(USER, &related).await.ok(200);
}

#[tokio::test]
async fn symbols_are_listed_by_name() {
    let api = Api::new();
    let repo = with_code(&api);
    let file_id = Uuid::new_v4();
    let chunk = |name: &str| SourceChunk {
        id: Uuid::new_v4(),
        file_id,
        repository_id: repo.id,
        chunk_type: ChunkType::Function,
        symbol_name: Some(name.to_owned()),
        start_line: 1,
        end_line: 2,
        content: "c".to_owned(),
        content_hash: "h".to_owned(),
        embedded: true,
    };
    api.test.store.tables().source_chunks.extend([chunk("run"), chunk("stop")]);
    let all = api.get(USER, &path(&repo, "symbols")).await.ok(200);
    assert_eq!(all.as_array().unwrap().len(), 2);
    let expected = json!([{
        "symbol_name": "run", "chunk_type": "function", "file_id": file_id,
        "start_line": 1, "end_line": 2,
    }]);
    assert_eq!(api.get(USER, &path(&repo, "symbols?name=run")).await.ok(200), expected);
}

#[tokio::test]
async fn overviews_answer_for_a_synced_repository() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    api.test.store.tables().repositories[0].last_synced_at = Some(now());
    let capabilities = api.get(USER, &path(&repo, "capabilities")).await.ok(200);
    assert_eq!(capabilities["full_name"], "cyberdyne/a");
    let readiness = api.get(USER, &path(&repo, "readiness")).await.ok(200);
    assert_eq!(readiness["gate"], "MVP");
    let history = api.get(USER, &path(&repo, "readiness-history")).await.ok(200);
    assert_eq!(history["history"], json!([]));
}
