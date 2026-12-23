use mnemosyne_core::domain::entities::{Repository, SourceChunk, SourceFile};
use mnemosyne_core::domain::enums::{ChunkType, IndexingMode};
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::ports::CodeMatch;
use mnemosyne_core::testing::{TestApp, repository, source_file};
use serde_json::json;
use uuid::Uuid;

use crate::{add, assert_refused};

fn code_repository(t: &TestApp) -> Repository {
    let indexing_mode = IndexingMode::CodeContext;
    add(t, Repository { indexing_mode, ..repository("cyberdyne/matforge") })
}

fn captured(repository_id: Uuid, path: &str, content: &str) -> SourceFile {
    SourceFile {
        content: Some(content.to_owned()),
        content_captured: true,
        ..source_file(repository_id, path)
    }
}

pub fn code_match() -> CodeMatch {
    CodeMatch {
        repository_id: Uuid::new_v4(),
        chunk_id: Uuid::new_v4(),
        file_id: Uuid::new_v4(),
        path: "src/gpu.cpp".to_owned(),
        symbol_name: Some("dispatch".to_owned()),
        chunk_type: "function".to_owned(),
        start_line: 1,
        end_line: 5,
        excerpt: "void dispatch()".to_owned(),
        score: 0.9,
    }
}

#[tokio::test]
async fn code_requires_a_synced_repository_with_source_code() {
    unrestricted(async {
        let t = TestApp::default();
        assert_refused!(t.app.search_code(Uuid::new_v4(), "q", 8).await, UnknownResource);

        let unsynced = add(&t, Repository { last_synced_at: None, ..repository("cyberdyne/a") });
        assert_refused!(t.app.search_code(unsynced.id, "q", 8).await, NotSynced);

        let indexing_mode = IndexingMode::CodeMetadata;
        let tree_only = add(&t, Repository { indexing_mode, ..repository("cyberdyne/b") });
        assert_refused!(t.app.search_code(tree_only.id, "q", 8).await, SourceNotIndexed);
        assert_refused!(t.app.symbols(tree_only.id, None).await, SourceNotIndexed);
    })
    .await;
}

#[tokio::test]
async fn code_search_stays_in_the_repository() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = code_repository(&t);
        t.models.script().code_matches = vec![code_match()];
        let found = t.app.search_code(repo.id, "dispatch kernels", 8).await.unwrap();
        assert_eq!(found[0].symbol_name.as_deref(), Some("dispatch"));
        assert_eq!(t.models.script().searches, [Some(vec![repo.id])]);
    })
    .await;
}

#[tokio::test]
async fn symbols_leave_out_unnamed_chunks() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = code_repository(&t);
        let chunk = |chunk_type, name: Option<&str>, start_line| SourceChunk {
            id: Uuid::new_v4(),
            file_id: Uuid::nil(),
            repository_id: repo.id,
            chunk_type,
            symbol_name: name.map(str::to_owned),
            start_line,
            end_line: start_line + 4,
            content: "...".to_owned(),
            content_hash: "c".to_owned(),
            embedded: false,
        };
        t.store.tables().source_chunks = vec![
            chunk(ChunkType::Window, None, 7),
            chunk(ChunkType::Class, Some("Backend"), 20),
            chunk(ChunkType::Function, Some("dispatch"), 1),
        ];
        let all = t.app.symbols(repo.id, None).await.unwrap();
        let names: Vec<_> = all.iter().filter_map(|s| s.symbol_name.as_deref()).collect();
        assert_eq!(names, ["dispatch", "Backend"]);

        let one = t.app.symbols(repo.id, Some("dispatch")).await.unwrap();
        assert_eq!((one.len(), one[0].chunk_type), (1, ChunkType::Function));
        assert_eq!(t.app.symbols(repo.id, Some("")).await.unwrap().len(), 2);
    })
    .await;
}

#[tokio::test]
async fn reading_file_content_is_audited() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = code_repository(&t);
        let file = captured(repo.id, "src/gpu.cpp", "void dispatch(){}");
        t.store.tables().files.push(file.clone());
        let caller = CallerIdentity { subject: "u1".to_owned(), ..CallerIdentity::default() };
        let content = t.app.file_content(repo.id, file.id, Some(&caller)).await.unwrap();
        assert_eq!(content["content"], "void dispatch(){}");
        let audit = &t.store.tables().audit;
        assert_eq!(audit[0].operation, "code.file_content");
        assert_eq!(audit[0].target.as_deref(), Some("src/gpu.cpp"));
    })
    .await;
}

#[tokio::test]
async fn unavailable_content_says_why() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = code_repository(&t);
        let secret = SourceFile { quarantined: true, ..source_file(repo.id, "a.py") };
        let skipped = source_file(repo.id, "b.py");
        t.store.tables().files.extend([secret.clone(), skipped.clone()]);
        for (file, reason) in [(secret, "quarantined"), (skipped, "not captured")] {
            let error = t.app.file_content(repo.id, file.id, None).await.unwrap_err();
            assert!(error.to_string().contains(reason), "{error}");
        }
        assert!(t.store.tables().audit.is_empty());
        assert_refused!(t.app.file_content(repo.id, Uuid::new_v4(), None).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn files_of_other_repositories_are_unknown() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = code_repository(&t);
        let foreign = captured(Uuid::new_v4(), "a.py", "x");
        t.store.tables().files.push(foreign.clone());
        assert_refused!(t.app.file_content(repo.id, foreign.id, None).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn related_files_follow_imports_both_ways() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = code_repository(&t);
        let backend = captured(repo.id, "src/backend.py", "from gpu import dispatch\n");
        let gpu = captured(repo.id, "src/gpu.py", "def dispatch(): ...\n");
        t.store.tables().files.extend([backend.clone(), gpu.clone()]);
        assert_eq!(
            t.app.related_files(repo.id, backend.id).await.unwrap(),
            json!({ "path": "src/backend.py", "imports": ["src/gpu.py"], "imported_by": [] })
        );
        assert_eq!(
            t.app.related_files(repo.id, gpu.id).await.unwrap(),
            json!({ "path": "src/gpu.py", "imports": [], "imported_by": ["src/backend.py"] })
        );
    })
    .await;
}

#[tokio::test]
async fn structure_is_available_without_source_code() {
    unrestricted(async {
        let t = TestApp::default();
        let indexing_mode = IndexingMode::CodeMetadata;
        let repo = add(&t, Repository { indexing_mode, ..repository("cyberdyne/a") });
        let python = |path: &str| SourceFile {
            language: Some("Python".to_owned()),
            ..source_file(repo.id, path)
        };
        let manifest = SourceFile {
            is_important: true,
            important_kind: Some("dependency_manifest".to_owned()),
            ..source_file(repo.id, "pyproject.toml")
        };
        t.store.tables().files.extend([python("src/a.py"), python("src/b.py"), manifest]);
        let structure = t.app.explain_structure(repo.id).await.unwrap();
        assert_eq!(structure["file_count"], 3);
        assert_eq!(structure["languages"], json!({ "Python": 2 }));
        assert_eq!(
            structure["important_files"],
            json!([{ "path": "pyproject.toml", "kind": "dependency_manifest" }])
        );
        assert_eq!(structure["key_symbols"], json!([]));
    })
    .await;
}
