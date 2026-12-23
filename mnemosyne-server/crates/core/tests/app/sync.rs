use mnemosyne_core::domain::entities::{Document, Issue, Repository, SourceFile, SyncJob};
use mnemosyne_core::domain::enums::{
    EmbeddingStatus, IndexingMode, IssueState, SyncStatus, SyncStep,
};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::testing::{TestApp, issue, pull_request, repository, repository_data};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{add, assert_refused};

const SECRET: &str = "aws = \"AKIAIOSFODNN7EXAMPLE\"\nkey=AKIAIOSFODNN7EXAMPLE";

struct Synced {
    t: TestApp,
    id: Uuid,
}

impl Synced {
    async fn new(indexing_mode: IndexingMode) -> Self {
        let t = TestApp::default();
        {
            let mut github = t.github.script();
            github.repositories = vec![repository_data(1, "cyberdyne/a")];
            for (path, content) in [
                ("README.md", "# Demo\n\nHello world."),
                ("docs/setup.md", "# Setup\n\nRun just install."),
                ("secrets/creds.md", "password = \"super-secret-value-123456\""),
                ("openspec/changes/add-x/proposal.md", "# Proposal add-x"),
                ("pyproject.toml", "[project]\n"),
                ("src/app.py", "def dispatch():\n    return 1\n\nclass Backend:\n    pass\n"),
                ("src/keys.py", SECRET),
            ] {
                github.add_file(path, 60, Some(content));
            }
            github.add_file("logo.png", 999, None);
            github.add_file("huge.py", 2_000_000, Some("x = 1\n"));
            let closed = Issue { state: IssueState::Closed, ..issue(Uuid::nil(), 2) };
            github.issues = vec![issue(Uuid::nil(), 1), closed];
            github.pull_requests = vec![pull_request(Uuid::nil(), 10)];
        }
        let connection_id = t.app.connect_token("ghp_secret_ab12").await.unwrap().id;
        let last_synced_at = None;
        let repo = repository("cyberdyne/a");
        let id = add(&t, Repository { connection_id, indexing_mode, last_synced_at, ..repo }).id;
        Self { t, id }
    }

    async fn run(&self) -> SyncJob {
        let job = self.t.app.trigger_sync(self.id, "test", 0.0).await.unwrap();
        self.t.app.run_sync(self.id, job.id).await.unwrap()
    }

    fn document(&self, path: &str) -> Option<Document> {
        self.t.store.tables().documents.iter().find(|d| d.path == path).cloned()
    }

    fn file(&self, path: &str) -> Option<SourceFile> {
        self.t.store.tables().files.iter().find(|f| f.path == path).cloned()
    }

    fn is_marked_synced(&self) -> bool {
        self.t.store.tables().repositories[0].last_synced_at.is_some()
    }

    fn summary(&self) -> Value {
        self.t.store.tables().metrics[&self.id].summary.clone()
    }
}

fn failed_steps(job: &SyncJob) -> Vec<SyncStep> {
    let failed = job.steps.iter().filter(|s| s.status == SyncStatus::Failed);
    failed.map(|s| s.step).collect()
}

#[tokio::test]
async fn a_sync_captures_project_content() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        assert_eq!(s.run().await.status, SyncStatus::Succeeded);
        assert!(s.document("README.md").is_some() && s.document("docs/setup.md").is_some());
        assert!(s.document("secrets/creds.md").is_none(), "denied by default");
        assert!(s.is_marked_synced());
        let tables = s.t.store.tables();
        assert_eq!((tables.issues.len(), tables.pull_requests.len()), (2, 1));
        assert_eq!(tables.openspec[0].change_id, "add-x");
        assert_eq!(tables.openspec[0].proposal.as_deref(), Some("# Proposal add-x"));
        assert!(tables.files.is_empty(), "this mode has no file tree");
        assert_eq!(tables.repositories[0].description.as_deref(), Some("demo"));
    })
    .await;
}

#[tokio::test]
async fn documents_only_mode_skips_issues_and_pull_requests() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::DocsOnly).await;
        assert_eq!(s.run().await.status, SyncStatus::Succeeded);
        let tables = s.t.store.tables();
        assert!(tables.issues.is_empty() && tables.pull_requests.is_empty());
    })
    .await;
}

#[tokio::test]
async fn metrics_summarize_the_sync() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        s.run().await;
        let summary = s.summary();
        assert_eq!(
            (&summary["has_readme"], &summary["has_openspec"]),
            (&json!(true), &json!(true))
        );
        assert_eq!((&summary["open_issues"], &summary["merged_prs"]), (&json!(1), &json!(1)));
        let tables = s.t.store.tables();
        assert_eq!(tables.metrics[&s.id].issue_metrics["total"], 2);
        assert_eq!(tables.metrics_history.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn webhook_updates_keep_facts_from_the_last_sync() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        s.t.github.script().has_releases = true;
        s.t.github.script().vulnerabilities = Some(json!({ "critical": 2, "high": 1 }));
        s.run().await;
        // Replaces the connection with the token, and keeps its repositories.
        s.t.app.connect_app("1", "99", "PRIVATE", "whsec").await.unwrap();
        let payload = json!({ "issue": { "number": 1 } });
        let event = crate::incremental_sync::event("issues", Some("edited"), payload);
        assert_eq!(s.t.app.process_webhook(&event).await.unwrap(), "processed");
        let summary = s.summary();
        assert_eq!(summary["has_releases"], true);
        assert_eq!(summary["vulnerabilities"], json!({ "critical": 2, "high": 1 }));
    })
    .await;
}

// -- documents and embeddings --------------------------------------------------------------

#[tokio::test]
async fn documents_with_secrets_are_quarantined() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        s.t.github.script().add_file("docs/keys.md", 9, Some(SECRET));
        s.run().await;
        let document = s.document("docs/keys.md").unwrap();
        assert!(document.quarantined);
        assert_eq!(document.content, None);
        assert_eq!(document.embedding_status, EmbeddingStatus::Skipped);
        assert!(!s.t.models.script().embedded_documents.contains_key(&document.id));
    })
    .await;
}

#[tokio::test]
async fn only_changed_documents_are_embedded_again() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        s.run().await;
        let readme = s.document("README.md").unwrap();
        assert_eq!(readme.embedding_status, EmbeddingStatus::Embedded);
        assert_eq!(s.t.models.script().embedded_documents[&readme.id], ["# Demo\n\nHello world."]);
        s.t.models.script().embedded_documents.clear();
        s.run().await;
        assert!(s.t.models.script().embedded_documents.is_empty());

        s.t.github.script().files.insert("README.md".to_owned(), "# New".to_owned());
        s.run().await;
        let embedded = s.t.models.script().embedded_documents.clone();
        assert_eq!(embedded, [(readme.id, vec!["# New".to_owned()])].into());
    })
    .await;
}

#[tokio::test]
async fn deleted_documents_are_removed() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        s.run().await;
        s.t.github.script().tree.retain(|entry| entry.path != "docs/setup.md");
        s.run().await;
        assert!(s.document("docs/setup.md").is_none() && s.document("README.md").is_some());
    })
    .await;
}

// -- failures ----------------------------------------------------------------------------

#[tokio::test]
async fn a_failed_step_keeps_the_other_results() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        s.t.github.script().issues_fail = true;
        let job = s.run().await;
        assert_eq!((job.status, failed_steps(&job)), (SyncStatus::Failed, vec![SyncStep::Issues]));
        let error = job.steps.iter().find_map(|step| step.error.as_deref());
        assert_eq!(error, Some("issues API is down"));
        assert!(s.document("README.md").is_some());
        assert!(!s.is_marked_synced());
    })
    .await;
}

#[tokio::test]
async fn failed_embeddings_only_degrade_a_sync() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::ProjectIntelligence).await;
        s.t.models.script().embedding_fails = true;
        let job = s.run().await;
        let failed = vec![SyncStep::Embeddings];
        assert_eq!((job.status, failed_steps(&job)), (SyncStatus::Degraded, failed));
        assert!(s.is_marked_synced());
    })
    .await;
}

#[tokio::test]
async fn a_sync_without_credentials_fails_and_can_be_repeated() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::DocsOnly).await;
        let token = s.t.store.tables().connections[0].encrypted_token.take();
        let job = s.t.app.trigger_sync(s.id, "test", 0.0).await.unwrap();
        assert!(s.t.app.run_sync(s.id, job.id).await.is_err());
        let status = s.t.app.sync_status(s.id).await.unwrap().unwrap().status;
        assert_eq!(status, SyncStatus::Failed);

        s.t.store.tables().connections[0].encrypted_token = token;
        assert_eq!(s.run().await.status, SyncStatus::Succeeded);
    })
    .await;
}

#[tokio::test]
async fn an_abandoned_sync_is_failed_and_can_be_repeated() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::DocsOnly).await;
        let job = s.t.app.trigger_sync(s.id, "test", 0.0).await.unwrap();
        assert_refused!(s.t.app.trigger_sync(s.id, "test", 0.0).await, SyncAlreadyRunning);

        s.t.app.abandon_sync(job.id).await.unwrap();
        let abandoned = s.t.app.sync_status(s.id).await.unwrap().unwrap();
        assert_eq!(abandoned.status, SyncStatus::Failed);
        assert!(abandoned.finished_at.is_some());
        assert_eq!(s.run().await.status, SyncStatus::Succeeded);
    })
    .await;
}

// -- file tree and source code ---------------------------------------------------------------

#[tokio::test]
async fn the_file_tree_marks_important_files() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::CodeMetadata).await;
        let job = s.run().await;
        assert_eq!(job.status, SyncStatus::Succeeded);
        assert!(job.steps.iter().all(|step| step.step != SyncStep::SourceCode));
        let manifest = s.file("pyproject.toml").unwrap();
        assert_eq!(manifest.important_kind.as_deref(), Some("dependency_manifest"));
        assert!(s.file("logo.png").unwrap().is_binary);
        assert!(s.file("secrets/creds.md").is_none(), "denied by default");
        assert!(!s.file("src/app.py").unwrap().content_captured);
        assert!(s.t.store.tables().source_chunks.is_empty());
    })
    .await;
}

#[tokio::test]
async fn source_code_is_captured_and_chunked() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::CodeContext).await;
        assert_eq!(s.run().await.status, SyncStatus::Succeeded);
        assert!(s.file("src/app.py").unwrap().content.unwrap().contains("dispatch"));
        let symbols = s.t.app.symbols(s.id, None).await.unwrap();
        let names: Vec<_> = symbols.iter().filter_map(|c| c.symbol_name.as_deref()).collect();
        assert!(names.contains(&"dispatch") && names.contains(&"Backend"), "{names:?}");
        let stored = s.t.store.tables().source_chunks.len();
        assert_eq!(s.t.models.script().embedded_chunks.len(), stored);
    })
    .await;
}

#[tokio::test]
async fn binary_and_large_files_are_not_captured() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::CodeContext).await;
        s.t.github.script().add_file("scene.model", 50, Some("glTF\0\0binary"));
        assert_eq!(s.run().await.status, SyncStatus::Succeeded);
        for path in ["logo.png", "huge.py", "scene.model"] {
            let file = s.file(path).unwrap();
            assert!(!file.content_captured && file.content.is_none(), "{path}");
        }
    })
    .await;
}

#[tokio::test]
async fn source_files_with_secrets_are_quarantined() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::CodeContext).await;
        s.run().await;
        let file = s.file("src/keys.py").unwrap();
        assert!(file.quarantined && !file.content_captured && file.content.is_none());
        assert!(s.t.store.tables().source_chunks.iter().all(|c| c.file_id != file.id));
    })
    .await;
}

#[tokio::test]
async fn only_changed_source_files_are_embedded_again() {
    unrestricted(async {
        let s = Synced::new(IndexingMode::CodeContext).await;
        s.run().await;
        s.t.models.script().embedded_chunks.clear();
        s.run().await;
        assert!(s.t.models.script().embedded_chunks.is_empty());

        let changed = "def dispatch():\n    return 999\n";
        s.t.github.script().files.insert("src/app.py".to_owned(), changed.to_owned());
        s.run().await;
        let app = s.file("src/app.py").unwrap();
        let script = s.t.models.script();
        assert!(!script.embedded_chunks.is_empty());
        assert!(script.embedded_chunks.iter().all(|c| c.file_id == app.id));
    })
    .await;
}
