//! What the tools add to the use cases. The use cases have tests of their own.

use chrono::DateTime;
use mnemosyne_core::domain::entities::Document;
use mnemosyne_core::domain::enums::{DocumentType, EmbeddingStatus, IndexingMode};
use mnemosyne_core::ports::{CodeMatch, DocumentMatch, StoredMetrics};
use mnemosyne_core::testing::{days_ago, issue, pull_request, repository, source_file};
use serde_json::{Value, json};
use uuid::Uuid;

use super::Mcp;

const NAME: &str = "cyberdyne/a";

fn a() -> Value {
    json!({ "full_name": NAME })
}

#[tokio::test]
async fn repositories_that_cannot_be_read_are_explained() {
    let mcp = Mcp::new();
    let mut disabled = repository("cyberdyne/disabled");
    disabled.enabled = false;
    mcp.add(disabled);
    let mut unsynced = repository("cyberdyne/new");
    unsynced.last_synced_at = None;
    mcp.add(unsynced);
    let mut docs_only = repository("cyberdyne/docs");
    docs_only.indexing_mode = IndexingMode::DocsOnly;
    mcp.add(docs_only);
    for (tool, name, code) in [
        ("mnemosyne_get_readme", "no/such", "unknown_repository"),
        ("mnemosyne_get_readme", "cyberdyne/disabled", "unknown_repository"),
        ("mnemosyne_get_repository_health", "cyberdyne/disabled", "unknown_repository"),
        ("mnemosyne_get_repository_capabilities", "no/such", "unknown_repository"),
        ("mnemosyne_get_repository_readiness", "no/such", "unknown_repository"),
        ("mnemosyne_get_readiness_history", "no/such", "unknown_repository"),
        ("mnemosyne_get_readme", "cyberdyne/new", "repository_not_synced"),
        ("mnemosyne_get_readme", "cyberdyne/docs", "not_found"),
        ("mnemosyne_list_issues", "cyberdyne/docs", "mode_excludes_content"),
        ("mnemosyne_list_pull_requests", "cyberdyne/docs", "mode_excludes_content"),
        ("mnemosyne_get_repository_tree", "cyberdyne/docs", "mode_excludes_content"),
        ("mnemosyne_get_repository_metrics", "cyberdyne/docs", "no_metrics"),
        ("mnemosyne_get_pr_review_metrics", "cyberdyne/docs", "not_found"),
    ] {
        assert_eq!(mcp.refused(tool, json!({ "full_name": name })).await, code, "{tool} {name}");
    }
    let search = json!({ "full_name": "cyberdyne/docs", "query": "x" });
    assert_eq!(mcp.refused("mnemosyne_search_code", search).await, "mode_excludes_content");
}

#[tokio::test]
async fn organizations_are_listed_with_counts_ignoring_case() {
    let mcp = Mcp::new();
    mcp.add(repository("beta/a"));
    mcp.add(repository("Acme/a"));
    let mut disabled = repository("Acme/b");
    disabled.enabled = false;
    mcp.add(disabled);
    let expected = json!([
        { "login": "Acme", "total_repos": 2, "indexed_repos": 1 },
        { "login": "beta", "total_repos": 1, "indexed_repos": 1 },
    ]);
    assert_eq!(mcp.ok("mnemosyne_list_organizations", json!({})).await, expected);
    let of_one = json!({ "organization": "ACME" });
    let listed = mcp.ok("mnemosyne_list_organization_repositories", of_one).await;
    assert_eq!((&listed[0]["indexed"], &listed[1]["indexed"]), (&json!(true), &json!(false)));
}

#[tokio::test]
async fn the_readme_is_returned_with_its_content() {
    let mcp = Mcp::new();
    let repo = mcp.add(repository(NAME));
    let readme = Document {
        id: Uuid::new_v4(),
        repository_id: repo.id,
        path: "README.md".to_owned(),
        kind: DocumentType::Readme,
        title: "Title".to_owned(),
        content: Some("# Content".to_owned()),
        content_hash: "h".to_owned(),
        last_commit_sha: None,
        quarantined: false,
        embedding_status: EmbeddingStatus::Embedded,
        captured_at: None,
    };
    mcp.test.store.tables().documents.push(readme);
    let expected = json!({ "path": "README.md", "title": "Title", "content": "# Content" });
    assert_eq!(mcp.ok("mnemosyne_get_readme", a()).await, expected);
    let index =
        json!([{ "path": "README.md", "type": "README", "title": "Title", "quarantined": false }]);
    assert_eq!(mcp.ok("mnemosyne_get_docs_index", a()).await, index);
}

#[tokio::test]
async fn single_issues_and_pull_requests_have_a_body() {
    let mcp = Mcp::new();
    let repo = mcp.add(repository(NAME));
    let mut found = issue(repo.id, 1);
    found.body = Some("details".to_owned());
    found.created_at = DateTime::from_timestamp(1_800_000_000, 0);
    let mut merged = pull_request(repo.id, 2);
    merged.body = Some("changes".to_owned());
    {
        let mut tables = mcp.test.store.tables();
        tables.issues.push(found);
        tables.pull_requests.push(merged);
    }
    let numbered = |number: i64| json!({ "full_name": NAME, "number": number });
    let issue = mcp.ok("mnemosyne_get_issue", numbered(1)).await;
    assert_eq!((&issue["number"], &issue["body"]), (&json!(1), &json!("details")));
    assert_eq!(issue["created_at"], "2027-01-15T08:00:00+00:00");
    let pull_request = mcp.ok("mnemosyne_get_pull_request", numbered(2)).await;
    assert_eq!(pull_request["body"], "changes");
    assert_eq!(mcp.refused("mnemosyne_get_issue", numbered(2)).await, "not_found");
    assert_eq!(mcp.refused("mnemosyne_get_pull_request", numbered(1)).await, "not_found");
    // Lists do not have it.
    let listed = mcp.ok("mnemosyne_list_issues", a()).await;
    assert!(listed[0].get("body").is_none());
    assert_eq!(mcp.ok("mnemosyne_list_pull_requests", a()).await[0]["number"], 2);
}

#[tokio::test]
async fn issues_are_ranked_by_relevance() {
    let mcp = Mcp::new();
    let repo = mcp.add(repository(NAME));
    let mut in_body = issue(repo.id, 1);
    in_body.body = Some("login".to_owned());
    let mut in_title = issue(repo.id, 2);
    in_title.title = "Login".to_owned();
    mcp.test.store.tables().issues.extend([in_body, in_title, issue(repo.id, 3)]);
    let search = |limit: i64| json!({ "full_name": NAME, "query": "login", "limit": limit });
    let found = mcp.ok("mnemosyne_search_issues", search(10)).await;
    let ranked: Vec<_> =
        found.as_array().unwrap().iter().map(|i| (&i["number"], &i["score"])).collect();
    assert_eq!(ranked, [(&json!(2), &json!(0.5)), (&json!(1), &json!(0.25))]);
    let one = mcp.ok("mnemosyne_search_issues", search(-1)).await;
    assert_eq!(one.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn stale_work_is_found_in_one_repository_or_all() {
    let mcp = Mcp::new();
    let repo = mcp.add(repository(NAME));
    let mut old = issue(repo.id, 1);
    old.created_at = Some(days_ago(50));
    old.updated_at = Some(days_ago(40));
    mcp.test.store.tables().issues.push(old);
    let stale = mcp.ok("mnemosyne_find_stale_issues", a()).await;
    assert_eq!(stale[0]["number"], 1);
    let recent = json!({ "full_name": NAME, "threshold_days": 45 });
    assert_eq!(mcp.ok("mnemosyne_find_stale_issues", recent).await, json!([]));
    assert_eq!(mcp.ok("mnemosyne_find_stale_prs", a()).await, json!([]));
    let everywhere = mcp.ok("mnemosyne_find_stale_issues_across_repos", json!({})).await;
    assert_eq!(everywhere[0]["full_name"], NAME);
    let none = mcp.ok("mnemosyne_find_stale_issues_across_repos", json!({ "limit": -1 })).await;
    assert_eq!(none, json!([]));
}

#[tokio::test]
async fn stored_metrics_are_returned_with_their_date() {
    let mcp = Mcp::new();
    let repo = mcp.add(repository(NAME));
    let metrics = StoredMetrics {
        issue_metrics: json!({ "total": 1 }),
        pr_metrics: json!({ "total": 2 }),
        summary: json!({ "documents": 3 }),
        computed_at: DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
    };
    mcp.test.store.tables().metrics.insert(repo.id, metrics);
    let date = "2027-01-15T08:00:00+00:00";
    let issues = mcp.ok("mnemosyne_get_issue_resolution_metrics", a()).await;
    assert_eq!(issues, json!({ "total": 1, "computed_at": date }));
    let pull_requests = mcp.ok("mnemosyne_get_pr_review_metrics", a()).await;
    assert_eq!(pull_requests, json!({ "total": 2, "computed_at": date }));
    let all = mcp.ok("mnemosyne_get_repository_metrics", a()).await;
    assert_eq!(all["metrics"]["summary"], json!({ "documents": 3 }));
    let summary = mcp.ok("mnemosyne_get_repository_summary", a()).await;
    assert_eq!(summary["summary"], json!({ "documents": 3 }));
}

#[tokio::test]
async fn searches_round_their_scores() {
    let mcp = Mcp::new();
    let mut repo = repository(NAME);
    repo.indexing_mode = IndexingMode::FullContext;
    let repo = mcp.add(repo);
    mcp.test.models.script().document_matches = vec![DocumentMatch {
        repository_id: repo.id,
        document_id: Uuid::new_v4(),
        path: "README.md".to_owned(),
        title: "A".to_owned(),
        doc_type: "README".to_owned(),
        excerpt: "about".to_owned(),
        score: 0.123_456,
    }];
    mcp.test.models.script().code_matches = vec![CodeMatch {
        repository_id: repo.id,
        chunk_id: Uuid::new_v4(),
        file_id: Uuid::new_v4(),
        path: "a.py".to_owned(),
        symbol_name: None,
        chunk_type: "module".to_owned(),
        start_line: 1,
        end_line: 2,
        excerpt: "x".to_owned(),
        score: 0.987_654,
    }];
    let query = json!({ "full_name": NAME, "query": "x", "limit": 1000 });
    assert_eq!(mcp.ok("mnemosyne_search_docs", query.clone()).await[0]["score"], 0.1235);
    assert_eq!(mcp.ok("mnemosyne_search_code", query).await[0]["score"], 0.9877);
    let kind = json!({ "query": "x", "kind": "people" });
    assert_eq!(mcp.refused("mnemosyne_search_all", kind).await, "invalid_kind");
}

#[tokio::test]
async fn files_are_addressed_by_path() {
    let mcp = Mcp::new();
    let mut repo = repository(NAME);
    repo.indexing_mode = IndexingMode::FullContext;
    let repo = mcp.add(repo);
    let mut captured = source_file(repo.id, "a.py");
    captured.content = Some("print()".to_owned());
    captured.content_captured = true;
    let mut quarantined = source_file(repo.id, "secret.py");
    quarantined.quarantined = true;
    mcp.test.store.tables().files.extend([captured, quarantined]);
    let file = |path: &str| json!({ "full_name": NAME, "path": path });
    let read = "mnemosyne_get_file_content";
    assert_eq!(mcp.ok(read, file("a.py")).await["content"], "print()");
    assert_eq!(mcp.refused(read, file("secret.py")).await, "content_unavailable");
    assert_eq!(mcp.refused(read, file("b.py")).await, "not_found");
    assert_eq!(mcp.refused("mnemosyne_get_related_files", file("b.py")).await, "not_found");
    let tree = mcp.ok("mnemosyne_get_repository_tree", a()).await;
    assert_eq!(tree["files"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn answers_and_context_packs_are_recorded() {
    let mcp = Mcp::new();
    mcp.add(repository(NAME));
    let task = json!({ "full_name": NAME, "task": "add login" });
    let pack = mcp.ok("mnemosyne_build_context_pack", task).await;
    assert_eq!((&pack["repository"], &pack["query"]), (&json!(NAME), &json!("add login")));
    let question = json!({ "full_name": NAME, "question": "what is it?" });
    let answer = mcp.ok("mnemosyne_answer_from_repo_context", question).await;
    assert_eq!(answer["grounded"], false);
    let document = mcp.ok("mnemosyne_generate_feature_document", a()).await;
    assert_eq!(document["full_name"], NAME);
    let tables = mcp.test.store.tables();
    let recorded: Vec<_> = tables.audit.iter().map(|entry| entry.operation.as_str()).collect();
    assert_eq!(recorded, ["mcp.context_pack", "mcp.ask"]);
}

#[tokio::test]
async fn memories_belong_to_a_repository_or_an_organization() {
    let mcp = Mcp::new();
    mcp.add(repository(NAME));
    let in_repo = json!({ "content": "one", "full_name": NAME, "organization": "ignored" });
    assert_eq!(mcp.ok("mnemosyne_remember", in_repo).await["kind"], "note");
    let in_org = json!({ "content": "two", "organization": "cyberdyne", "kind": "decision" });
    assert_eq!(mcp.ok("mnemosyne_remember", in_org).await["author"], "user-1");
    let recalled =
        mcp.ok("mnemosyne_recall", json!({ "organization": "cyberdyne", "query": "TWO" })).await;
    assert_eq!(recalled["memories"].as_array().unwrap().len(), 1);
    for (tool, arguments, code) in [
        ("mnemosyne_remember", json!({ "content": "x" }), "invalid_request"),
        ("mnemosyne_remember", json!({ "content": "x", "full_name": "" }), "invalid_request"),
        ("mnemosyne_recall", json!({}), "invalid_request"),
        ("mnemosyne_recall", json!({ "full_name": "no/such" }), "unknown_repository"),
        ("mnemosyne_forget", json!({ "memory_id": "7" }), "invalid_request"),
    ] {
        assert_eq!(mcp.refused(tool, arguments).await, code, "{tool}");
    }
    let unknown = json!({ "memory_id": Uuid::new_v4() });
    assert_eq!(mcp.ok("mnemosyne_forget", unknown).await, json!({ "deleted": false }));
}

#[tokio::test]
async fn openspec_coverage_separates_the_repositories() {
    let mcp = Mcp::new();
    mcp.add(repository(NAME));
    let organization = json!({ "organization": "cyberdyne" });
    let with = mcp.ok("mnemosyne_list_repositories_with_openspec", organization.clone()).await;
    assert_eq!(with, json!([]));
    let without = mcp.ok("mnemosyne_list_repositories_missing_openspec", organization).await;
    assert_eq!(without.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn comparing_stops_at_an_unknown_repository() {
    let mcp = Mcp::new();
    mcp.add(repository(NAME));
    let compare = "mnemosyne_compare_repositories";
    let known = mcp.ok(compare, json!({ "full_names": [NAME] })).await;
    assert_eq!(known["comparison"].as_array().unwrap().len(), 1);
    let code = mcp.refused(compare, json!({ "full_names": [NAME, "no/such"] })).await;
    assert_eq!(code, "unknown_repository");
}
