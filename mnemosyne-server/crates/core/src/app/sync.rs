//! A full sync of one repository.
//!
//! Steps run in order and are recorded one by one. A failed step does not stop the others.
//! Running a sync again changes nothing that did not change on GitHub.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use uuid::Uuid;

use super::App;
use super::incremental_sync::found;
use super::metrics::RemoteFacts;
use crate::domain::chunker::CodeChunker;
use crate::domain::entities::{
    Document, OpenSpecChange, Repository, SourceChunk, SourceFile, SyncJob, now,
};
use crate::domain::enums::{EmbeddingStatus, SyncStep};
use crate::domain::path_policy::{IGNORE_FILE_NAME, PathPolicy};
use crate::domain::text::{sha256_hex, truncate_chars};
use crate::domain::{documents, files, openspec, secrets};
use crate::error::{AppError, AppResult};
use crate::ports::{RepositoryAccess, RepositoryData, TreeEntry};

const MAX_ERROR_CHARS: usize = 500;

/// State shared by the steps of one sync.
struct SyncRun {
    repository: Repository,
    token: String,
    tree: Option<Arc<[TreeEntry]>>,
    policy: Option<Arc<PathPolicy>>,
}

impl SyncRun {
    fn access(&self) -> RepositoryAccess<'_> {
        RepositoryAccess {
            token: &self.token,
            full_name: self.repository.full_name.as_str(),
            repository_id: self.repository.id,
        }
    }
}

impl App {
    /// Run a queued sync job. The queue guarantees that no other sync of the repository runs.
    pub async fn run_sync(&self, repository_id: Uuid, job_id: Uuid) -> AppResult<SyncJob> {
        let repository = self.repository(repository_id).await?;
        let mut job = self
            .ports
            .sync_jobs
            .get(job_id)
            .await?
            .ok_or_else(|| AppError::UnknownResource(format!("sync job {job_id} not found")))?;
        if let Err(error) = self.run_steps(repository, &mut job).await {
            // Without this the job would count as running and block every later sync.
            job.fail(now());
            self.ports.sync_jobs.save(&job).await?;
            return Err(error);
        }
        Ok(job)
    }

    /// Mark a sync as failed that crashed or timed out before it could do so itself.
    pub async fn abandon_sync(&self, job_id: Uuid) -> AppResult<()> {
        if let Some(mut job) = self.ports.sync_jobs.get(job_id).await? {
            job.fail(now());
            self.ports.sync_jobs.save(&job).await?;
        }
        Ok(())
    }

    async fn run_steps(&self, repository: Repository, job: &mut SyncJob) -> AppResult<()> {
        job.start(now());
        self.ports.sync_jobs.save(job).await?;
        let token = self.credential_for(repository.connection_id).await?;
        let mut run = SyncRun { repository, token, tree: None, policy: None };

        let steps: Vec<SyncStep> = job.steps.iter().map(|s| s.step).collect();
        for step in steps {
            let outcome = self.run_step(step, &mut run).await;
            if let Err(error) = &outcome {
                let repository = &run.repository.full_name;
                tracing::error!(%error, %step, %repository, "sync step failed");
            }
            let outcome = outcome
                .map(|items| items as i64)
                .map_err(|error| truncate_chars(&error.to_string(), MAX_ERROR_CHARS).to_owned());
            job.record_step(step, outcome);
            self.ports.sync_jobs.save(job).await?;
        }
        job.finish(now());
        self.ports.sync_jobs.save(job).await?;
        if job.essential_succeeded() {
            run.repository.last_synced_at = job.finished_at;
            self.ports.repositories.save(&run.repository).await?;
        }
        Ok(())
    }

    /// Run one step; returns the number of items it processed.
    async fn run_step(&self, step: SyncStep, run: &mut SyncRun) -> AppResult<usize> {
        match step {
            SyncStep::Metadata => self.sync_metadata(run).await,
            SyncStep::Docs => self.sync_documents(run).await,
            SyncStep::OpenSpec => self.sync_openspec(run).await,
            SyncStep::Issues => self.sync_issues(run).await,
            SyncStep::PullRequests => self.sync_pull_requests(run).await,
            SyncStep::FileTree => self.sync_file_tree(run).await,
            SyncStep::SourceCode => self.sync_source_code(run).await,
            SyncStep::Embeddings => self.sync_embeddings(run).await,
            SyncStep::Metrics => self.sync_metrics(run).await,
        }
    }

    async fn sync_metadata(&self, run: &mut SyncRun) -> AppResult<usize> {
        let data = self.ports.github.repository(run.access()).await?;
        apply_metadata(&mut run.repository, data);
        self.ports.repositories.save(&run.repository).await?;
        Ok(1)
    }

    /// The repository's tree, fetched once per sync.
    async fn tree(&self, run: &mut SyncRun) -> AppResult<Arc<[TreeEntry]>> {
        if let Some(tree) = &run.tree {
            return Ok(tree.clone());
        }
        let branch = &run.repository.default_branch;
        let tree: Arc<[TreeEntry]> = self.ports.github.tree(run.access(), branch).await?.into();
        run.tree = Some(tree.clone());
        Ok(tree)
    }

    /// The repository's ignore rules, read once per sync.
    async fn policy(&self, run: &mut SyncRun) -> AppResult<Arc<PathPolicy>> {
        if let Some(policy) = &run.policy {
            return Ok(policy.clone());
        }
        let tree = self.tree(run).await?;
        let rules = if tree.iter().any(|entry| entry.path == IGNORE_FILE_NAME) {
            Some(self.ports.github.file_content(run.access(), IGNORE_FILE_NAME).await?)
        } else {
            None
        };
        let policy = Arc::new(PathPolicy::from_ignore_file(rules.as_deref()));
        run.policy = Some(policy.clone());
        Ok(policy)
    }

    async fn sync_documents(&self, run: &mut SyncRun) -> AppResult<usize> {
        let policy = self.policy(run).await?;
        let tree = self.tree(run).await?;
        let mut seen = HashSet::new();
        let mut captured = 0;
        for entry in tree.iter() {
            if !documents::is_documentation_path(&entry.path) || policy.is_ignored(&entry.path) {
                continue;
            }
            seen.insert(entry.path.clone());
            captured += usize::from(self.capture_document(run, entry).await?);
        }
        self.ports.documents.delete_missing(run.repository.id, &seen).await?;
        Ok(captured)
    }

    /// Store a document unless it is unchanged; false when GitHub no longer has it.
    async fn capture_document(&self, run: &SyncRun, entry: &TreeEntry) -> AppResult<bool> {
        let path = &entry.path;
        let content = found(self.ports.github.file_content(run.access(), path).await)?;
        let Some(content) = content else { return Ok(false) };
        let content_hash = sha256_hex(content.as_bytes());
        let existing = self.ports.documents.get_by_path(run.repository.id, path).await?;
        if existing.is_some_and(|d| d.content_hash == content_hash) {
            return Ok(true);
        }
        let quarantined = secrets::has_secrets(&content);
        let document = Document {
            id: Uuid::new_v4(),
            repository_id: run.repository.id,
            path: path.clone(),
            kind: documents::classify(path),
            title: documents::title(path, &content),
            content: (!quarantined).then_some(content),
            content_hash,
            last_commit_sha: Some(entry.sha.clone()),
            quarantined,
            embedding_status: if quarantined {
                EmbeddingStatus::Skipped
            } else {
                EmbeddingStatus::Pending
            },
            captured_at: Some(now()),
        };
        self.ports.documents.save(&document).await?;
        Ok(true)
    }

    async fn sync_openspec(&self, run: &mut SyncRun) -> AppResult<usize> {
        let policy = self.policy(run).await?;
        let tree = self.tree(run).await?;
        let paths: HashSet<&str> = tree.iter().map(|entry| entry.path.as_str()).collect();
        let captured = tree.iter().map(|e| e.path.as_str()).filter(|p| !policy.is_ignored(p));
        let folders = openspec::find_change_folders(captured);
        for (folder, change_id) in &folders {
            let mut contents = HashMap::new();
            for path in openspec::interesting_files(folder) {
                if !paths.contains(path.as_str()) {
                    continue;
                }
                let content = self.ports.github.file_content(run.access(), &path).await;
                if let Some(content) = found(content)? {
                    contents.insert(path, content);
                }
            }
            let all_paths = tree.iter().map(|entry| entry.path.as_str());
            let parsed = openspec::parse_change(folder, change_id, all_paths, &contents);
            let change = OpenSpecChange {
                id: Uuid::new_v4(),
                repository_id: run.repository.id,
                content_hash: parsed.content_hash(),
                change_id: parsed.change_id,
                path: parsed.path,
                status: parsed.status,
                proposal: parsed.proposal,
                design: parsed.design,
                tasks: parsed.tasks,
                affected_specs: parsed.affected_specs,
            };
            self.ports.openspec.save(&change).await?;
        }
        Ok(folders.len())
    }

    async fn sync_issues(&self, run: &SyncRun) -> AppResult<usize> {
        let issues = self.ports.github.issues(run.access()).await?;
        self.ports.issues.save_many(&issues).await?;
        let milestones = self.ports.github.milestones(run.access()).await?;
        self.ports.milestones.replace_for_repository(run.repository.id, &milestones).await?;
        Ok(issues.len())
    }

    async fn sync_pull_requests(&self, run: &SyncRun) -> AppResult<usize> {
        let prs = self.ports.github.pull_requests(run.access()).await?;
        self.ports.pull_requests.save_many(&prs).await?;
        Ok(prs.len())
    }

    async fn sync_file_tree(&self, run: &mut SyncRun) -> AppResult<usize> {
        let policy = self.policy(run).await?;
        let tree = self.tree(run).await?;
        let repository_id = run.repository.id;
        let files: Vec<SourceFile> = tree
            .iter()
            .filter(|entry| !policy.is_ignored(&entry.path))
            .map(|entry| source_file(repository_id, entry))
            .collect();
        self.ports.files.replace_tree(repository_id, &files).await?;
        Ok(files.len())
    }

    async fn sync_source_code(&self, run: &mut SyncRun) -> AppResult<usize> {
        let policy = self.policy(run).await?;
        let files = self.ports.files.list_without_content(run.repository.id).await?;
        let mut captured = 0;
        for file in files {
            let is_source = !file.is_binary
                && file.size_bytes <= self.settings.source_size_cap_bytes
                && !policy.is_ignored(&file.path);
            if is_source {
                captured += usize::from(self.capture_source(run, file).await?);
            }
        }
        Ok(captured)
    }

    /// Store, chunk and embed a changed file; false when there is nothing to capture.
    async fn capture_source(&self, run: &SyncRun, mut file: SourceFile) -> AppResult<bool> {
        let content = found(self.ports.github.file_content(run.access(), &file.path).await)?;
        // PostgreSQL text cannot hold a NUL; content with one is binary anyway.
        let Some(content) = content.filter(|text| !text.contains('\0')) else {
            return Ok(false);
        };
        let content_hash = sha256_hex(content.as_bytes());
        if file.content_captured && file.content_hash.as_ref() == Some(&content_hash) {
            return Ok(false);
        }
        file.content_hash = Some(content_hash);
        file.quarantined = secrets::has_secrets(&content);
        file.content_captured = !file.quarantined;
        let chunks = if file.quarantined { Vec::new() } else { self.chunk_source(&file, &content) };
        file.content = file.content_captured.then_some(content);
        self.ports.files.save_content(&file).await?;
        self.ports.source_chunks.replace_for_file(file.id, &chunks).await?;
        self.ports.embeddings.embed_source_chunks(&chunks).await?;
        Ok(file.content_captured)
    }

    fn chunk_source(&self, file: &SourceFile, content: &str) -> Vec<SourceChunk> {
        let chunker = CodeChunker {
            window_lines: self.settings.code_window_lines,
            overlap: self.settings.code_window_overlap,
            ..CodeChunker::default()
        };
        chunker
            .chunk(content, file.language.as_deref())
            .into_iter()
            .map(|chunk| SourceChunk {
                id: Uuid::new_v4(),
                file_id: file.id,
                repository_id: file.repository_id,
                chunk_type: chunk.chunk_type,
                symbol_name: chunk.symbol_name,
                start_line: line_number(chunk.start_line),
                end_line: line_number(chunk.end_line),
                content_hash: sha256_hex(chunk.content.as_bytes()),
                content: chunk.content,
                embedded: false,
            })
            .collect()
    }

    async fn sync_embeddings(&self, run: &SyncRun) -> AppResult<usize> {
        let id = run.repository.id;
        let mut embedded = 0;
        for listed in self.ports.documents.list_without_content(id).await? {
            if listed.embedding_status != EmbeddingStatus::Pending || listed.quarantined {
                continue;
            }
            // Loaded one at a time to keep memory flat.
            let Some(mut document) = self.ports.documents.get(listed.id).await? else { continue };
            let Some(content) = &document.content else { continue };
            let chunks = documents::chunk_markdown(content);
            self.ports.embeddings.embed_document(document.id, id, &chunks).await?;
            document.embedding_status = EmbeddingStatus::Embedded;
            self.ports.documents.save(&document).await?;
            embedded += 1;
        }
        Ok(embedded)
    }

    /// Releases and alerts are best effort: when GitHub fails, the stored values stay.
    async fn sync_metrics(&self, run: &SyncRun) -> AppResult<usize> {
        let repository = &run.repository.full_name;
        let has_releases = self.ports.github.has_releases(run.access()).await;
        let vulnerabilities = self.ports.github.vulnerabilities(run.access()).await;
        let facts = RemoteFacts {
            has_releases: has_releases
                .inspect_err(|error| tracing::warn!(%error, %repository, "releases check failed"))
                .ok(),
            vulnerabilities: vulnerabilities
                .inspect_err(|error| tracing::warn!(%error, %repository, "alerts check failed"))
                .unwrap_or_default(),
        };
        self.recompute_metrics(&run.repository, facts).await?;
        Ok(1)
    }
}

pub(super) fn apply_metadata(repository: &mut Repository, data: RepositoryData) {
    repository.description = data.description;
    repository.default_branch = data.default_branch;
    repository.primary_language = data.primary_language;
    repository.archived = data.archived;
    repository.github_updated_at = data.updated_at;
}

fn source_file(repository_id: Uuid, entry: &TreeEntry) -> SourceFile {
    let importance = files::importance(&entry.path);
    SourceFile {
        id: Uuid::new_v4(),
        repository_id,
        path: entry.path.clone(),
        extension: files::extension(&entry.path),
        language: files::language(&entry.path).map(str::to_owned),
        size_bytes: entry.size,
        sha: entry.sha.clone(),
        is_binary: entry.is_binary,
        is_important: importance.is_some(),
        important_kind: importance.map(str::to_owned),
        last_seen_at: Some(now()),
        content: None,
        content_captured: false,
        content_hash: None,
        quarantined: false,
    }
}

fn line_number(line: usize) -> i32 {
    i32::try_from(line).unwrap_or(i32::MAX)
}
