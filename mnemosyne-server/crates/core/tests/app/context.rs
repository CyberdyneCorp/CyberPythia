use mnemosyne_core::domain::entities::{
    Issue, OpenSpecChange, PullRequest, Repository, SourceFile, now,
};
use mnemosyne_core::domain::enums::{IndexingMode, OpenSpecStatus};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::ports::DocumentMatch;
use mnemosyne_core::testing::{TestApp, issue, pull_request, repository, source_file};
use serde_json::json;
use uuid::Uuid;

use crate::code::code_match;
use crate::{add, assert_refused, set_metrics};

fn with_mode(t: &TestApp, indexing_mode: IndexingMode) -> Repository {
    add(t, Repository { indexing_mode, ..repository("cyberdyne/matforge") })
}

fn document_match(path: &str, score: f64) -> DocumentMatch {
    DocumentMatch {
        repository_id: Uuid::new_v4(),
        document_id: Uuid::new_v4(),
        path: path.to_owned(),
        title: "GPU backend".to_owned(),
        doc_type: "DOCS".to_owned(),
        excerpt: "The GPU backend dispatches kernels...".to_owned(),
        score,
    }
}

fn test_app() -> TestApp {
    let t = TestApp::default();
    t.models.script().document_matches = vec![document_match("docs/gpu-backend.md", 0.9)];
    t
}

#[tokio::test]
async fn context_requires_a_synced_repository() {
    unrestricted(async {
        let t = test_app();
        assert_refused!(t.app.context_pack(Uuid::new_v4(), "task").await, UnknownResource);
        let id = add(&t, Repository { last_synced_at: None, ..repository("cyberdyne/a") }).id;
        assert_refused!(t.app.context_pack(id, "task").await, NotSynced);
        assert_refused!(t.app.ask(id, "question").await, NotSynced);
        assert_refused!(t.app.search_documents(id, "query", 8).await, NotSynced);
    })
    .await;
}

#[tokio::test]
async fn a_pack_combines_everything_relevant() {
    unrestricted(async {
        let t = test_app();
        let repo = with_mode(&t, IndexingMode::ProjectIntelligence);
        let id = repo.id;
        let titled = |number, title: &str| Issue { title: title.to_owned(), ..issue(id, number) };
        t.store.tables().issues = vec![titled(42, "Add OpenCL backend"), titled(43, "Fix typo")];
        t.store.tables().pull_requests = vec![PullRequest {
            title: "Refactor GPU backend abstraction".to_owned(),
            ..pull_request(id, 61)
        }];
        t.store.tables().openspec = vec![OpenSpecChange {
            id: Uuid::new_v4(),
            repository_id: id,
            change_id: "add-gpu-backend".to_owned(),
            path: "openspec/changes/add-gpu-backend".to_owned(),
            status: OpenSpecStatus::Active,
            proposal: Some("GPU backend for OpenCL and Metal".to_owned()),
            design: None,
            tasks: None,
            affected_specs: Vec::new(),
            content_hash: String::new(),
        }];
        set_metrics(&t, id, json!({}), json!({}), json!({ "documents": 3, "open_issues": 1 }));

        let pack = t.app.context_pack(id, "Implement OpenCL backend").await.unwrap().content;
        assert_eq!(pack.relevant_docs[0].path, "docs/gpu-backend.md");
        let numbers: Vec<i64> = pack.relevant_issues.iter().map(|i| i.number).collect();
        assert_eq!(numbers, [42]);
        assert_eq!(pack.relevant_pull_requests[0].number, 61);
        assert_eq!(pack.relevant_openspec_changes[0].change_id, "add-gpu-backend");
        assert_eq!(
            pack.repository_summary,
            "cyberdyne/matforge: d. Primary language: Python. Indexing mode: \
             project_intelligence. Docs: 3 (README: None, OpenSpec changes: 0). Issues \
             open/closed: 1/0. PRs open/merged: 0/0."
        );
        assert!(pack.risks.iter().any(|r| r.contains("add-gpu-backend")), "{:?}", pack.risks);
        assert_eq!(pack.suggested_next_steps[0], "Read docs/gpu-backend.md first.");
    })
    .await;
}

#[tokio::test]
async fn a_pack_leaves_out_what_the_mode_does_not_index() {
    unrestricted(async {
        let t = test_app();
        let repo = with_mode(&t, IndexingMode::DocsOnly);
        t.store.tables().issues = vec![issue(repo.id, 1)];
        t.models.script().code_matches = vec![code_match()];
        let pack = t.app.context_pack(repo.id, "i1").await.unwrap().content;
        assert!(pack.relevant_issues.is_empty() && pack.source_chunks.is_empty());
        let excluded = ["issues", "pull_requests", "files", "source_code"];
        assert_eq!(pack.excluded_categories, excluded);
        let risk = "Content not indexed in this mode: files, issues, pull_requests, source_code";
        assert_eq!(pack.risks, [risk]);
    })
    .await;
}

#[tokio::test]
async fn a_pack_includes_text_files_from_the_tree() {
    unrestricted(async {
        let t = test_app();
        let id = with_mode(&t, IndexingMode::CodeMetadata).id;
        let image = SourceFile { is_binary: true, ..source_file(id, "gpu/backend/cuda.png") };
        let source = source_file(id, "src/backend/gpu/cuda_backend.cpp");
        t.store.tables().files = vec![image, source];
        let pack = t.app.context_pack(id, "gpu backend cuda").await.unwrap().content;
        let paths: Vec<&str> = pack.relevant_files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["src/backend/gpu/cuda_backend.cpp"]);
    })
    .await;
}

#[tokio::test]
async fn a_pack_includes_source_code() {
    unrestricted(async {
        let t = test_app();
        let id = with_mode(&t, IndexingMode::CodeContext).id;
        t.models.script().code_matches = vec![code_match()];
        let pack = t.app.context_pack(id, "dispatch kernels").await.unwrap().content;
        assert_eq!(pack.source_chunks[0].symbol_name.as_deref(), Some("dispatch"));
        assert!(!pack.excluded_categories.contains(&"source_code".to_owned()));
    })
    .await;
}

#[tokio::test]
async fn packs_are_reused_until_the_next_sync() {
    unrestricted(async {
        let t = test_app();
        let id = with_mode(&t, IndexingMode::ProjectIntelligence).id;
        let first = t.app.context_pack(id, "Implement OpenCL backend").await.unwrap();
        let second = t.app.context_pack(id, " implement opencl BACKEND").await.unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(t.store.tables().context_packs.len(), 1);

        t.store.tables().repositories[0].last_synced_at = Some(now());
        let third = t.app.context_pack(id, "Implement OpenCL backend").await.unwrap();
        assert_ne!(first.id, third.id);
    })
    .await;
}

#[tokio::test]
async fn answers_cite_each_document_once() {
    unrestricted(async {
        let t = test_app();
        let id = with_mode(&t, IndexingMode::ProjectIntelligence).id;
        t.models.script().document_matches = vec![
            document_match("docs/2fa.md", 0.6),
            document_match("docs/2fa.md", 0.8),
            document_match("README.md", 0.5),
        ];
        let answer = t.app.ask(id, "how does 2fa work?").await.unwrap();
        assert!(answer.grounded);
        let sources: Vec<_> = answer.sources.iter().map(|s| (s.path.as_str(), s.score)).collect();
        assert_eq!(sources, [("docs/2fa.md", 0.8), ("README.md", 0.5)]);
        let questions = &t.models.script().questions;
        assert_eq!(questions[0].1.len(), 3);
        assert!(questions[0].1[0].starts_with("[docs/2fa.md] "));
    })
    .await;
}

#[tokio::test]
async fn questions_without_context_are_not_sent_to_the_model() {
    unrestricted(async {
        let t = test_app();
        let id = with_mode(&t, IndexingMode::ProjectIntelligence).id;
        t.models.script().document_matches = vec![document_match("README.md", 0.05)];
        let answer = t.app.ask(id, "what is the billing model?").await.unwrap();
        assert!(!answer.grounded && answer.sources.is_empty());
        assert_eq!(
            answer.answer,
            "The indexed context does not cover this question. Indexed content types for this \
             repository: documentation, openspec, issues, pull_requests."
        );
        assert!(t.models.script().questions.is_empty());
    })
    .await;
}
