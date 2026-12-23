//! In-memory ports, and builders for entities, for tests of this and other crates.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::Duration;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::app::{App, AppSettings};
use crate::domain::entities::{
    AgentMemory, ApiKey, AuditRecord, ContextPack, Document, GitHubConnection, Issue,
    MetricsSnapshot, Milestone, OpenSpecChange, Organization, PullRequest, ReadinessSnapshot,
    Repository, SourceChunk, SourceFile, Symbol, SyncJob, SyncRun, Timestamp, WebhookDelivery, now,
};
use crate::domain::enums::{IndexingMode, IssueState, PullRequestState, RepositoryVisibility};
use crate::domain::full_name::RepositoryFullName;
use crate::domain::org_scope::is_allowed;
use crate::domain::text::strip;
use crate::ports::*;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An [`App`] on in-memory ports, with access to what the ports hold.
pub struct TestApp {
    pub app: App,
    pub store: Arc<InMemoryStore>,
    pub github: Arc<FakeGitHub>,
    pub models: Arc<FakeModels>,
    pub notifier: Arc<FakeNotifier>,
}

impl Default for TestApp {
    fn default() -> Self {
        Self::with_settings(|_| {})
    }
}

impl TestApp {
    pub fn with_settings(change: impl FnOnce(&mut AppSettings)) -> Self {
        let store = Arc::new(InMemoryStore::default());
        let github = Arc::new(FakeGitHub::default());
        let models = Arc::new(FakeModels::default());
        let notifier = Arc::new(FakeNotifier::default());
        let ports = Ports {
            connections: store.clone(),
            repositories: store.clone(),
            documents: store.clone(),
            openspec: store.clone(),
            issues: store.clone(),
            pull_requests: store.clone(),
            files: store.clone(),
            source_chunks: store.clone(),
            milestones: store.clone(),
            sync_jobs: store.clone(),
            sync_runs: store.clone(),
            organizations: store.clone(),
            context_packs: store.clone(),
            metrics: store.clone(),
            metrics_history: store.clone(),
            readiness_history: store.clone(),
            memories: store.clone(),
            audit: store.clone(),
            api_keys: store.clone(),
            webhook_deliveries: store.clone(),
            queue: store.clone(),
            sync_lock: store.clone(),
            embeddings: models.clone(),
            github: github.clone(),
            github_app: github.clone(),
            cipher: Arc::new(FakeCipher),
            answerer: models.clone(),
            notifier: notifier.clone(),
        };
        let mut settings = settings();
        change(&mut settings);
        Self { app: App::new(ports, settings), store, github, models, notifier }
    }
}

fn settings() -> AppSettings {
    AppSettings {
        public_api_base_url: "https://api.example.ai".to_owned(),
        github_web_base_url: "https://github.com".to_owned(),
        state_secret: "hmac-secret".to_owned(),
        source_size_cap_bytes: 1_000_000,
        code_window_lines: 80,
        code_window_overlap: 10,
        default_org_sync_enabled: true,
        scheduled_discovery_enabled: true,
        scheduled_sync_stagger_seconds: 0.0,
        scheduled_sync_max_repos_per_run: 0,
        auto_enable_new_repos: true,
        auto_enable_mode: IndexingMode::ProjectIntelligence,
        auto_enable_archived: false,
        alert_digest_enabled: true,
        history_retention_days: 0,
    }
}

// -- builders ----------------------------------------------------------------------

pub fn days_ago(days: i64) -> Timestamp {
    now() - Duration::days(days)
}

/// An enabled, synced repository. Panics on an invalid name.
pub fn repository(full_name: &str) -> Repository {
    let id = Uuid::new_v4();
    Repository {
        id,
        connection_id: Uuid::new_v4(),
        github_id: (id.as_u128() >> 66) as i64,
        full_name: RepositoryFullName::try_from(full_name.to_owned()).expect("valid name"),
        description: Some("d".to_owned()),
        visibility: RepositoryVisibility::Private,
        default_branch: "main".to_owned(),
        primary_language: Some("Python".to_owned()),
        archived: false,
        github_updated_at: Some(now()),
        enabled: true,
        indexing_mode: IndexingMode::ProjectIntelligence,
        last_synced_at: Some(now()),
    }
}

/// An open issue created and updated now.
pub fn issue(repository_id: Uuid, number: i64) -> Issue {
    Issue {
        id: Uuid::new_v4(),
        repository_id,
        github_issue_id: number,
        number,
        title: format!("i{number}"),
        body: None,
        state: IssueState::Open,
        author: Some("alice".to_owned()),
        labels: Vec::new(),
        assignees: Vec::new(),
        milestone: None,
        created_at: Some(now()),
        updated_at: Some(now()),
        closed_at: None,
        comments_count: 0,
        first_response_at: None,
        reopened_count: 0,
    }
}

/// A pull request by bob, reviewed by carol, created two days ago and merged now.
pub fn pull_request(repository_id: Uuid, number: i64) -> PullRequest {
    PullRequest {
        id: Uuid::new_v4(),
        repository_id,
        github_pr_id: number,
        number,
        title: format!("pr{number}"),
        body: None,
        state: PullRequestState::Merged,
        merged: true,
        author: Some("bob".to_owned()),
        reviewers: vec!["carol".to_owned()],
        created_at: Some(days_ago(2)),
        updated_at: Some(now()),
        closed_at: Some(now()),
        merged_at: Some(now()),
        first_review_at: Some(now()),
        changed_files: 1,
        additions: 5,
        deletions: 1,
        review_decision: Some("APPROVED".to_owned()),
    }
}

/// A text file whose content was not captured.
pub fn source_file(repository_id: Uuid, path: &str) -> SourceFile {
    SourceFile {
        id: Uuid::new_v4(),
        repository_id,
        path: path.to_owned(),
        extension: None,
        language: None,
        size_bytes: 100,
        sha: "s".to_owned(),
        is_binary: false,
        is_important: false,
        important_kind: None,
        last_seen_at: None,
        content: None,
        content_captured: false,
        content_hash: None,
        quarantined: false,
    }
}

pub fn repository_data(github_id: i64, full_name: &str) -> RepositoryData {
    RepositoryData {
        github_id,
        full_name: full_name.to_owned(),
        description: Some("demo".to_owned()),
        visibility: RepositoryVisibility::Private,
        default_branch: "main".to_owned(),
        primary_language: Some("Python".to_owned()),
        archived: false,
        updated_at: Some(now()),
    }
}

// -- storage -----------------------------------------------------------------------

/// Everything the persistence, queue and lock ports hold.
#[derive(Default)]
pub struct Tables {
    pub connections: Vec<GitHubConnection>,
    pub repositories: Vec<Repository>,
    pub documents: Vec<Document>,
    pub openspec: Vec<OpenSpecChange>,
    pub issues: Vec<Issue>,
    pub pull_requests: Vec<PullRequest>,
    pub files: Vec<SourceFile>,
    pub source_chunks: Vec<SourceChunk>,
    pub milestones: Vec<Milestone>,
    pub sync_jobs: Vec<SyncJob>,
    pub sync_runs: Vec<SyncRun>,
    pub organizations: BTreeMap<String, bool>,
    pub context_packs: Vec<ContextPack>,
    pub metrics: HashMap<Uuid, StoredMetrics>,
    pub metrics_history: Vec<MetricsSnapshot>,
    pub readiness_history: Vec<ReadinessSnapshot>,
    pub memories: Vec<AgentMemory>,
    pub audit: Vec<AuditRecord>,
    pub api_keys: Vec<ApiKey>,
    pub webhook_deliveries: Vec<WebhookDelivery>,
    /// Queued jobs with their delay in seconds.
    pub jobs: Vec<(Job, f64)>,
    pub locks: HashSet<Uuid>,
    /// Repositories for which queueing a sync breaks.
    pub broken_queue_for: HashSet<Uuid>,
}

#[derive(Default)]
pub struct InMemoryStore(Mutex<Tables>);

impl InMemoryStore {
    /// Do not hold the result across an `await`.
    pub fn tables(&self) -> MutexGuard<'_, Tables> {
        lock(&self.0)
    }
}

/// Replace the matching item, or add it.
fn upsert<T>(items: &mut Vec<T>, item: T, is_same: impl Fn(&T) -> bool) {
    match items.iter_mut().find(|existing| is_same(existing)) {
        Some(existing) => *existing = item,
        None => items.push(item),
    }
}

fn select<T: Clone>(items: &[T], matches: impl Fn(&T) -> bool) -> Vec<T> {
    items.iter().filter(|item| matches(item)).cloned().collect()
}

fn newest_first<T: Clone, K: Ord>(items: &[T], limit: i64, key: impl Fn(&T) -> K) -> Vec<T> {
    let mut items = items.to_vec();
    items.sort_by_key(|item| std::cmp::Reverse(key(item)));
    items.truncate(limit as usize);
    items
}

fn remove<T>(items: &mut Vec<T>, matches: impl Fn(&T) -> bool) -> u64 {
    let before = items.len();
    items.retain(|item| !matches(item));
    (before - items.len()) as u64
}

fn group<T>(items: Vec<T>, key: impl Fn(&T) -> Uuid) -> HashMap<Uuid, Vec<T>> {
    let mut groups: HashMap<Uuid, Vec<T>> = HashMap::new();
    for item in items {
        groups.entry(key(&item)).or_default().push(item);
    }
    groups
}

#[async_trait]
impl ConnectionStore for InMemoryStore {
    async fn save(&self, connection: &GitHubConnection) -> PortResult<()> {
        let id = connection.id;
        upsert(&mut self.tables().connections, connection.clone(), |c| c.id == id);
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<GitHubConnection>> {
        Ok(self.tables().connections.iter().find(|c| c.id == id).cloned())
    }

    async fn get_by_owner(&self, owner: &str) -> PortResult<Option<GitHubConnection>> {
        Ok(self.tables().connections.iter().find(|c| c.owner == owner).cloned())
    }

    async fn list_all(&self) -> PortResult<Vec<GitHubConnection>> {
        let mut connections = self.tables().connections.clone();
        connections.sort_by(|a, b| a.owner.cmp(&b.owner));
        Ok(connections)
    }

    async fn delete(&self, id: Uuid) -> PortResult<()> {
        let mut tables = self.tables();
        remove(&mut tables.connections, |c| c.id == id);
        remove(&mut tables.repositories, |r| r.connection_id == id);
        Ok(())
    }
}

#[async_trait]
impl RepositoryStore for InMemoryStore {
    async fn save_many(&self, repositories: &[Repository]) -> PortResult<()> {
        let mut tables = self.tables();
        for repository in repositories {
            let mut repository = repository.clone();
            let is_same = |r: &Repository| r.id == repository.id;
            if !tables.repositories.iter().any(is_same) {
                let known =
                    tables.repositories.iter().find(|r| r.github_id == repository.github_id);
                repository.id = known.map_or(repository.id, |r| r.id);
            }
            let id = repository.id;
            upsert(&mut tables.repositories, repository, |r| r.id == id);
        }
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<Repository>> {
        let found = self.tables().repositories.iter().find(|r| r.id == id).cloned();
        Ok(found.filter(|r| is_allowed(r.full_name.owner())))
    }

    async fn get_by_full_name(&self, full_name: &str) -> PortResult<Option<Repository>> {
        let tables = self.tables();
        let found = tables.repositories.iter().find(|r| r.full_name.as_str() == full_name);
        Ok(found.filter(|r| is_allowed(r.full_name.owner())).cloned())
    }

    async fn list_all(&self, enabled_only: bool) -> PortResult<Vec<Repository>> {
        let mut repositories = select(&self.tables().repositories, |r| {
            is_allowed(r.full_name.owner()) && (r.enabled || !enabled_only)
        });
        repositories.sort_by_key(|r| r.full_name.as_str().to_lowercase());
        Ok(repositories)
    }
}

#[async_trait]
impl DocumentStore for InMemoryStore {
    async fn save(&self, document: &Document) -> PortResult<()> {
        let mut tables = self.tables();
        let mut document = document.clone();
        let key = (document.repository_id, document.path.clone());
        let is_same = |d: &Document| (d.repository_id, &d.path) == (key.0, &key.1);
        if let Some(existing) = tables.documents.iter().find(|d| is_same(d)) {
            document.id = existing.id;
        }
        upsert(&mut tables.documents, document, is_same);
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<Document>> {
        Ok(self.tables().documents.iter().find(|d| d.id == id).cloned())
    }

    async fn get_by_path(&self, repository_id: Uuid, path: &str) -> PortResult<Option<Document>> {
        let tables = self.tables();
        let mut documents = tables.documents.iter();
        Ok(documents.find(|d| d.repository_id == repository_id && d.path == path).cloned())
    }

    async fn list_without_content(&self, repository_id: Uuid) -> PortResult<Vec<Document>> {
        let mut documents = select(&self.tables().documents, |d| d.repository_id == repository_id);
        documents.sort_by(|a, b| a.path.cmp(&b.path));
        documents.iter_mut().for_each(|d| d.content = None);
        Ok(documents)
    }

    async fn delete_missing(
        &self,
        repository_id: Uuid,
        seen_paths: &HashSet<String>,
    ) -> PortResult<u64> {
        Ok(remove(&mut self.tables().documents, |d| {
            d.repository_id == repository_id && !seen_paths.contains(&d.path)
        }))
    }
}

#[async_trait]
impl OpenSpecStore for InMemoryStore {
    async fn save(&self, change: &OpenSpecChange) -> PortResult<()> {
        let mut tables = self.tables();
        let mut change = change.clone();
        let key = (change.repository_id, change.change_id.clone());
        let is_same = |c: &OpenSpecChange| (c.repository_id, &c.change_id) == (key.0, &key.1);
        if let Some(existing) = tables.openspec.iter().find(|c| is_same(c)) {
            change.id = existing.id;
        }
        upsert(&mut tables.openspec, change, is_same);
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<OpenSpecChange>> {
        let mut changes = select(&self.tables().openspec, |c| c.repository_id == repository_id);
        changes.sort_by(|a, b| a.change_id.cmp(&b.change_id));
        Ok(changes)
    }
}

#[async_trait]
impl IssueStore for InMemoryStore {
    async fn save_many(&self, issues: &[Issue]) -> PortResult<()> {
        let mut tables = self.tables();
        for issue in issues {
            let mut issue = issue.clone();
            let key = (issue.repository_id, issue.number);
            let is_same = |i: &Issue| (i.repository_id, i.number) == key;
            if let Some(existing) = tables.issues.iter().find(|i| is_same(i)) {
                issue.id = existing.id;
            }
            upsert(&mut tables.issues, issue, is_same);
        }
        Ok(())
    }

    async fn get_by_number(&self, repository_id: Uuid, number: i64) -> PortResult<Option<Issue>> {
        let tables = self.tables();
        let mut issues = tables.issues.iter();
        Ok(issues.find(|i| (i.repository_id, i.number) == (repository_id, number)).cloned())
    }

    async fn list(
        &self,
        repository_id: Uuid,
        filter: WorkItemFilter<'_>,
    ) -> PortResult<Vec<Issue>> {
        let mut issues = select(&self.tables().issues, |i| {
            i.repository_id == repository_id
                && filter.state.is_none_or(|state| i.state.to_string() == state)
                && filter.label.is_none_or(|label| i.labels.iter().any(|l| l == label))
        });
        issues.sort_by_key(|i| -i.number);
        Ok(issues)
    }
}

#[async_trait]
impl PullRequestStore for InMemoryStore {
    async fn save_many(&self, pull_requests: &[PullRequest]) -> PortResult<()> {
        let mut tables = self.tables();
        for pr in pull_requests {
            let mut pr = pr.clone();
            let key = (pr.repository_id, pr.number);
            let is_same = |p: &PullRequest| (p.repository_id, p.number) == key;
            if let Some(existing) = tables.pull_requests.iter().find(|p| is_same(p)) {
                pr.id = existing.id;
            }
            upsert(&mut tables.pull_requests, pr, is_same);
        }
        Ok(())
    }

    async fn get_by_number(
        &self,
        repository_id: Uuid,
        number: i64,
    ) -> PortResult<Option<PullRequest>> {
        let tables = self.tables();
        let mut prs = tables.pull_requests.iter();
        Ok(prs.find(|p| (p.repository_id, p.number) == (repository_id, number)).cloned())
    }

    async fn list(
        &self,
        repository_id: Uuid,
        filter: WorkItemFilter<'_>,
    ) -> PortResult<Vec<PullRequest>> {
        let mut prs = select(&self.tables().pull_requests, |p| {
            p.repository_id == repository_id
                && filter.state.is_none_or(|state| p.state.to_string() == state)
                && filter.author.is_none_or(|author| p.author.as_deref() == Some(author))
        });
        prs.sort_by_key(|p| -p.number);
        Ok(prs)
    }
}

#[async_trait]
impl FileStore for InMemoryStore {
    async fn replace_tree(&self, repository_id: Uuid, files: &[SourceFile]) -> PortResult<()> {
        let mut tables = self.tables();
        let prior = select(&tables.files, |f| f.repository_id == repository_id);
        remove(&mut tables.files, |f| f.repository_id == repository_id);
        for file in files {
            let mut file = file.clone();
            let unchanged = |f: &&SourceFile| f.path == file.path && f.sha == file.sha;
            if let Some(existing) = prior.iter().find(unchanged).cloned() {
                file.id = existing.id;
                file.content = existing.content;
                file.content_captured = existing.content_captured;
                file.content_hash = existing.content_hash;
                file.quarantined = existing.quarantined;
            }
            tables.files.push(file);
        }
        Ok(())
    }

    async fn list_without_content(&self, repository_id: Uuid) -> PortResult<Vec<SourceFile>> {
        let mut files = self.list_with_content(repository_id).await?;
        files.iter_mut().for_each(|f| f.content = None);
        Ok(files)
    }

    async fn list_with_content(&self, repository_id: Uuid) -> PortResult<Vec<SourceFile>> {
        let mut files = select(&self.tables().files, |f| f.repository_id == repository_id);
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<SourceFile>> {
        Ok(self.tables().files.iter().find(|f| f.id == id).cloned())
    }

    async fn get_by_path(&self, repository_id: Uuid, path: &str) -> PortResult<Option<SourceFile>> {
        let tables = self.tables();
        let mut files = tables.files.iter();
        Ok(files.find(|f| f.repository_id == repository_id && f.path == path).cloned())
    }

    async fn save_content(&self, file: &SourceFile) -> PortResult<()> {
        if let Some(stored) = self.tables().files.iter_mut().find(|f| f.id == file.id) {
            stored.content.clone_from(&file.content);
            stored.content_captured = file.content_captured;
            stored.content_hash.clone_from(&file.content_hash);
            stored.quarantined = file.quarantined;
        }
        Ok(())
    }
}

#[async_trait]
impl SourceChunkStore for InMemoryStore {
    async fn replace_for_file(&self, file_id: Uuid, chunks: &[SourceChunk]) -> PortResult<()> {
        let mut tables = self.tables();
        remove(&mut tables.source_chunks, |c| c.file_id == file_id);
        tables.source_chunks.extend_from_slice(chunks);
        Ok(())
    }

    async fn list_symbols(
        &self,
        repository_id: Uuid,
        name: Option<&str>,
    ) -> PortResult<Vec<Symbol>> {
        let mut chunks = select(&self.tables().source_chunks, |c| {
            c.repository_id == repository_id && (name.is_none() || c.symbol_name.as_deref() == name)
        });
        chunks.sort_by_key(|c| c.start_line);
        Ok(chunks
            .into_iter()
            .map(|c| Symbol {
                symbol_name: c.symbol_name,
                chunk_type: c.chunk_type,
                file_id: c.file_id,
                start_line: c.start_line,
                end_line: c.end_line,
            })
            .collect())
    }
}

#[async_trait]
impl MilestoneStore for InMemoryStore {
    async fn replace_for_repository(
        &self,
        repository_id: Uuid,
        milestones: &[Milestone],
    ) -> PortResult<()> {
        let mut tables = self.tables();
        remove(&mut tables.milestones, |m| m.repository_id == repository_id);
        tables.milestones.extend_from_slice(milestones);
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<Milestone>> {
        let mut milestones =
            select(&self.tables().milestones, |m| m.repository_id == repository_id);
        milestones.sort_by_key(|m| m.number);
        Ok(milestones)
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<Milestone>>> {
        let mut milestones = self.tables().milestones.clone();
        milestones.sort_by_key(|m| m.number);
        Ok(group(milestones, |m| m.repository_id))
    }
}

#[async_trait]
impl SyncJobStore for InMemoryStore {
    async fn save(&self, job: &SyncJob) -> PortResult<()> {
        let id = job.id;
        upsert(&mut self.tables().sync_jobs, job.clone(), |j| j.id == id);
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<SyncJob>> {
        Ok(self.tables().sync_jobs.iter().find(|j| j.id == id).cloned())
    }

    async fn get_latest(&self, repository_id: Uuid) -> PortResult<Option<SyncJob>> {
        let jobs = select(&self.tables().sync_jobs, |j| j.repository_id == repository_id);
        Ok(jobs.into_iter().max_by_key(|j| j.started_at))
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<SyncJob>> {
        Ok(newest_first(&self.tables().sync_jobs, limit, |j| j.started_at))
    }
}

#[async_trait]
impl SyncRunStore for InMemoryStore {
    async fn record(&self, run: &SyncRun) -> PortResult<()> {
        self.tables().sync_runs.push(run.clone());
        Ok(())
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<SyncRun>> {
        Ok(newest_first(&self.tables().sync_runs, limit, |r| r.finished_at))
    }
}

#[async_trait]
impl OrganizationStore for InMemoryStore {
    async fn add_missing(&self, logins: &[String], sync_enabled: bool) -> PortResult<()> {
        let mut tables = self.tables();
        for login in logins {
            tables.organizations.entry(login.clone()).or_insert(sync_enabled);
        }
        Ok(())
    }

    async fn list_all(&self) -> PortResult<Vec<Organization>> {
        let tables = self.tables();
        let organizations = tables.organizations.iter();
        Ok(organizations
            .map(|(login, enabled)| Organization { login: login.clone(), sync_enabled: *enabled })
            .collect())
    }

    async fn set_enabled(&self, login: &str, enabled: bool) -> PortResult<Option<Organization>> {
        let mut tables = self.tables();
        let Some(stored) = tables.organizations.get_mut(login) else { return Ok(None) };
        *stored = enabled;
        Ok(Some(Organization { login: login.to_owned(), sync_enabled: enabled }))
    }
}

#[async_trait]
impl ContextPackStore for InMemoryStore {
    async fn save(&self, pack: &ContextPack) -> PortResult<()> {
        self.tables().context_packs.push(pack.clone());
        Ok(())
    }

    async fn find_cached(
        &self,
        repository_id: Uuid,
        query: &str,
        mode: IndexingMode,
        sync_timestamp: Option<Timestamp>,
    ) -> PortResult<Option<ContextPack>> {
        let normalized = |query: &str| strip(query).to_lowercase();
        let tables = self.tables();
        let mut newest_first = tables.context_packs.iter().rev();
        Ok(newest_first
            .find(|p| {
                (p.repository_id, p.mode, p.sync_timestamp) == (repository_id, mode, sync_timestamp)
                    && normalized(&p.query) == normalized(query)
            })
            .cloned())
    }
}

#[async_trait]
impl MetricsStore for InMemoryStore {
    async fn save(&self, repository_id: Uuid, metrics: &StoredMetrics) -> PortResult<()> {
        self.tables().metrics.insert(repository_id, metrics.clone());
        Ok(())
    }

    async fn get(&self, repository_id: Uuid) -> PortResult<Option<StoredMetrics>> {
        Ok(self.tables().metrics.get(&repository_id).cloned())
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, StoredMetrics>> {
        Ok(self.tables().metrics.clone())
    }
}

#[async_trait]
impl MetricsHistoryStore for InMemoryStore {
    async fn record(&self, snapshot: &MetricsSnapshot) -> PortResult<()> {
        let key = (snapshot.repository_id, snapshot.captured_on);
        upsert(&mut self.tables().metrics_history, snapshot.clone(), |s| {
            (s.repository_id, s.captured_on) == key
        });
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<MetricsSnapshot>> {
        let all = MetricsHistoryStore::list_all(self).await?;
        Ok(all.get(&repository_id).cloned().unwrap_or_default())
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<MetricsSnapshot>>> {
        let mut snapshots = self.tables().metrics_history.clone();
        snapshots.sort_by_key(|s| s.captured_on);
        Ok(group(snapshots, |s| s.repository_id))
    }

    async fn prune(&self, retention_days: i64) -> PortResult<u64> {
        let oldest = days_ago(retention_days).date_naive();
        Ok(remove(&mut self.tables().metrics_history, |s| s.captured_on < oldest))
    }
}

#[async_trait]
impl ReadinessHistoryStore for InMemoryStore {
    async fn record(&self, snapshot: &ReadinessSnapshot) -> PortResult<()> {
        let key = (snapshot.repository_id, snapshot.captured_on);
        upsert(&mut self.tables().readiness_history, snapshot.clone(), |s| {
            (s.repository_id, s.captured_on) == key
        });
        Ok(())
    }

    async fn list_by_repository(&self, repository_id: Uuid) -> PortResult<Vec<ReadinessSnapshot>> {
        let all = ReadinessHistoryStore::list_all(self).await?;
        Ok(all.get(&repository_id).cloned().unwrap_or_default())
    }

    async fn list_all(&self) -> PortResult<HashMap<Uuid, Vec<ReadinessSnapshot>>> {
        let mut snapshots = self.tables().readiness_history.clone();
        snapshots.sort_by_key(|s| s.captured_on);
        Ok(group(snapshots, |s| s.repository_id))
    }

    async fn prune(&self, retention_days: i64) -> PortResult<u64> {
        let oldest = days_ago(retention_days).date_naive();
        Ok(remove(&mut self.tables().readiness_history, |s| s.captured_on < oldest))
    }
}

fn filter_memories(memories: &[AgentMemory], filter: MemoryFilter<'_>) -> Vec<AgentMemory> {
    let query = filter.query.map(str::to_lowercase);
    let found = select(memories, |m| {
        filter.kind.is_none_or(|kind| m.kind == kind)
            && query.as_ref().is_none_or(|q| m.content.to_lowercase().contains(q))
    });
    newest_first(&found, filter.limit, |m| m.created_at)
}

#[async_trait]
impl MemoryStore for InMemoryStore {
    async fn save(&self, memory: &AgentMemory) -> PortResult<()> {
        self.tables().memories.push(memory.clone());
        Ok(())
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<AgentMemory>> {
        Ok(self.tables().memories.iter().find(|m| m.id == id).cloned())
    }

    async fn list_for_repository(
        &self,
        repository_id: Uuid,
        filter: MemoryFilter<'_>,
    ) -> PortResult<Vec<AgentMemory>> {
        let owned = select(&self.tables().memories, |m| m.repository_id == Some(repository_id));
        Ok(filter_memories(&owned, filter))
    }

    async fn list_for_organization(
        &self,
        organization: &str,
        filter: MemoryFilter<'_>,
    ) -> PortResult<Vec<AgentMemory>> {
        if !is_allowed(organization) {
            return Ok(Vec::new());
        }
        let owned =
            select(&self.tables().memories, |m| m.organization.as_deref() == Some(organization));
        Ok(filter_memories(&owned, filter))
    }

    async fn delete(&self, id: Uuid) -> PortResult<bool> {
        Ok(remove(&mut self.tables().memories, |m| m.id == id) > 0)
    }
}

#[async_trait]
impl AuditStore for InMemoryStore {
    async fn record(&self, entry: &AuditRecord) -> PortResult<()> {
        self.tables().audit.push(entry.clone());
        Ok(())
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<AuditRecord>> {
        Ok(newest_first(&self.tables().audit, limit, |a| a.occurred_at))
    }
}

#[async_trait]
impl ApiKeyStore for InMemoryStore {
    async fn save(&self, key: &ApiKey) -> PortResult<()> {
        self.tables().api_keys.push(key.clone());
        Ok(())
    }

    async fn get_by_hash(&self, key_hash: &str) -> PortResult<Option<ApiKey>> {
        Ok(self.tables().api_keys.iter().find(|k| k.key_hash == key_hash).cloned())
    }

    async fn list_all(&self) -> PortResult<Vec<ApiKey>> {
        Ok(newest_first(&self.tables().api_keys, i64::MAX, |k| k.created_at))
    }

    async fn revoke(&self, id: Uuid) -> PortResult<bool> {
        let mut tables = self.tables();
        let key = tables.api_keys.iter_mut().find(|k| k.id == id);
        Ok(key.map(|k| k.revoked = true).is_some())
    }

    async fn delete(&self, id: Uuid) -> PortResult<bool> {
        Ok(remove(&mut self.tables().api_keys, |k| k.id == id) > 0)
    }
}

#[async_trait]
impl WebhookDeliveryStore for InMemoryStore {
    async fn exists(&self, delivery_id: &str) -> PortResult<bool> {
        Ok(self.tables().webhook_deliveries.iter().any(|d| d.delivery_id == delivery_id))
    }

    async fn record(&self, delivery: &WebhookDelivery) -> PortResult<()> {
        self.tables().webhook_deliveries.push(delivery.clone());
        Ok(())
    }

    async fn list_recent(&self, limit: i64) -> PortResult<Vec<WebhookDelivery>> {
        Ok(newest_first(&self.tables().webhook_deliveries, limit, |d| d.received_at))
    }
}

#[async_trait]
impl JobQueue for InMemoryStore {
    async fn enqueue(&self, job: &Job, delay_seconds: f64) -> PortResult<()> {
        let mut tables = self.tables();
        if let Job::SyncRepository { repository_id, .. } = job {
            anyhow::ensure!(!tables.broken_queue_for.contains(repository_id), "queue is down");
        }
        tables.jobs.push((job.clone(), delay_seconds));
        Ok(())
    }
}

#[async_trait]
impl SyncLock for InMemoryStore {
    async fn acquire(&self, repository_id: Uuid) -> PortResult<bool> {
        Ok(self.tables().locks.insert(repository_id))
    }

    async fn release(&self, repository_id: Uuid) -> PortResult<()> {
        self.tables().locks.remove(&repository_id);
        Ok(())
    }

    async fn is_locked(&self, repository_id: Uuid) -> PortResult<bool> {
        Ok(self.tables().locks.contains(&repository_id))
    }
}

// -- models, notifications and encryption ----------------------------------------------

/// What the embedding store and answerer return, and what they were asked.
#[derive(Default)]
pub struct ModelScript {
    pub document_matches: Vec<DocumentMatch>,
    pub code_matches: Vec<CodeMatch>,
    pub embedding_fails: bool,
    pub embedded_documents: HashMap<Uuid, Vec<String>>,
    pub embedded_chunks: Vec<SourceChunk>,
    /// The repositories of each search; `None` = everything.
    pub searches: Vec<Option<Vec<Uuid>>>,
    pub questions: Vec<(String, Vec<String>)>,
}

#[derive(Default)]
pub struct FakeModels(Mutex<ModelScript>);

impl FakeModels {
    /// Do not hold the result across an `await`.
    pub fn script(&self) -> MutexGuard<'_, ModelScript> {
        lock(&self.0)
    }

    fn record_search(&self, scope: SearchScope<'_>) {
        self.script().searches.push(match scope {
            SearchScope::Everything => None,
            SearchScope::Repositories(ids) => Some(ids.to_vec()),
        });
    }
}

#[async_trait]
impl EmbeddingStore for FakeModels {
    async fn embed_document(
        &self,
        document_id: Uuid,
        _repository_id: Uuid,
        chunks: &[String],
    ) -> PortResult<()> {
        let mut script = self.script();
        anyhow::ensure!(!script.embedding_fails, "embeddings provider is down");
        script.embedded_documents.insert(document_id, chunks.to_vec());
        Ok(())
    }

    async fn embed_source_chunks(&self, chunks: &[SourceChunk]) -> PortResult<()> {
        self.script().embedded_chunks.extend_from_slice(chunks);
        Ok(())
    }

    async fn search_documents(
        &self,
        scope: SearchScope<'_>,
        _query: &str,
        limit: i64,
    ) -> PortResult<Vec<DocumentMatch>> {
        self.record_search(scope);
        Ok(self.script().document_matches.iter().take(limit as usize).cloned().collect())
    }

    async fn search_code(
        &self,
        scope: SearchScope<'_>,
        _query: &str,
        limit: i64,
    ) -> PortResult<Vec<CodeMatch>> {
        self.record_search(scope);
        Ok(self.script().code_matches.iter().take(limit as usize).cloned().collect())
    }
}

#[async_trait]
impl Answerer for FakeModels {
    async fn answer(&self, question: &str, context: &[String]) -> PortResult<String> {
        self.script().questions.push((question.to_owned(), context.to_vec()));
        Ok(format!("Answer citing {} blocks.", context.len()))
    }
}

/// Records what was sent.
#[derive(Default)]
pub struct FakeNotifier(Mutex<Vec<Value>>);

impl FakeNotifier {
    pub fn sent(&self) -> Vec<Value> {
        lock(&self.0).clone()
    }
}

#[async_trait]
impl Notifier for FakeNotifier {
    fn is_configured(&self) -> bool {
        true
    }

    async fn send(&self, payload: &Value) -> bool {
        lock(&self.0).push(payload.clone());
        true
    }
}

/// "Encrypts" by adding a prefix.
pub struct FakeCipher;

impl Cipher for FakeCipher {
    fn encrypt(&self, plaintext: &str) -> PortResult<Vec<u8>> {
        Ok(format!("enc:{plaintext}").into_bytes())
    }

    fn decrypt(&self, ciphertext: &[u8]) -> PortResult<String> {
        let text = std::str::from_utf8(ciphertext)?;
        text.strip_prefix("enc:").map(str::to_owned).ok_or_else(|| anyhow::anyhow!("not encrypted"))
    }
}

// -- GitHub ------------------------------------------------------------------------

/// What GitHub returns.
pub struct GitHubScript {
    pub account: CredentialInfo,
    pub repositories: Vec<RepositoryData>,
    pub installation_repositories: Vec<RepositoryData>,
    pub files: HashMap<String, String>,
    pub tree: Vec<TreeEntry>,
    pub issues: Vec<Issue>,
    pub pull_requests: Vec<PullRequest>,
    pub milestones: Vec<Milestone>,
    pub has_releases: bool,
    pub vulnerabilities: Option<Value>,
    pub app_credentials: AppCredentials,
    /// Rejects every credential.
    pub unauthorized: bool,
    /// Rejects App credentials and manifest codes.
    pub app_fails: bool,
    /// Rejects endpoints that need a user token, as GitHub does for installation tokens.
    pub no_user_endpoints: bool,
    /// Listing issues breaks.
    pub issues_fail: bool,
}

impl Default for GitHubScript {
    fn default() -> Self {
        let permissions = ["contents", "issues", "pull_requests", "metadata"];
        Self {
            account: CredentialInfo {
                login: "cyberdyne".to_owned(),
                owner_type: "Organization".to_owned(),
                permissions: permissions.map(str::to_owned).to_vec(),
            },
            repositories: Vec::new(),
            installation_repositories: Vec::new(),
            files: HashMap::new(),
            tree: Vec::new(),
            issues: Vec::new(),
            pull_requests: Vec::new(),
            milestones: Vec::new(),
            has_releases: false,
            vulnerabilities: None,
            app_credentials: AppCredentials {
                app_id: "424242".to_owned(),
                private_key_pem: "PRIVATE".to_owned(),
                webhook_secret: "whsec".to_owned(),
                owner_login: "cyberdyne".to_owned(),
                html_url: "https://github.com/apps/mnemosyne-cyberdyne".to_owned(),
            },
            unauthorized: false,
            app_fails: false,
            no_user_endpoints: false,
            issues_fail: false,
        }
    }
}

impl GitHubScript {
    /// Add a file to the tree, with content unless `content` is `None`.
    pub fn add_file(&mut self, path: &str, size: i64, content: Option<&str>) {
        self.tree.push(TreeEntry {
            path: path.to_owned(),
            sha: format!("sha of {path}"),
            size,
            is_binary: path.ends_with(".png"),
        });
        if let Some(content) = content {
            self.files.insert(path.to_owned(), content.to_owned());
        }
    }

    fn authorize(&self) -> GitHubResult<()> {
        if self.unauthorized {
            return Err(GitHubError::Unauthorized("bad token".to_owned()));
        }
        Ok(())
    }

    fn authorize_user(&self) -> GitHubResult<()> {
        if self.no_user_endpoints {
            return Err(GitHubError::Unauthorized("403 Forbidden for /user".to_owned()));
        }
        self.authorize()
    }

    fn authorize_app(&self) -> GitHubResult<()> {
        if self.app_fails {
            return Err(GitHubError::App("bad app credentials".to_owned()));
        }
        Ok(())
    }
}

fn not_found(what: impl std::fmt::Display) -> GitHubError {
    GitHubError::NotFound(what.to_string())
}

#[derive(Default)]
pub struct FakeGitHub(Mutex<GitHubScript>);

impl FakeGitHub {
    /// Do not hold the result across an `await`.
    pub fn script(&self) -> MutexGuard<'_, GitHubScript> {
        lock(&self.0)
    }
}

#[async_trait]
impl GitHub for FakeGitHub {
    async fn validate_token(&self, _token: &str) -> GitHubResult<CredentialInfo> {
        let script = self.script();
        script.authorize_user()?;
        Ok(script.account.clone())
    }

    async fn validate_installation_token(
        &self,
        _token: &str,
        owner: Option<&str>,
    ) -> GitHubResult<CredentialInfo> {
        let script = self.script();
        script.authorize()?;
        let mut account = script.account.clone();
        if let Some(owner) = owner {
            account.login = owner.to_owned();
        }
        Ok(account)
    }

    async fn list_repositories(&self, _token: &str) -> GitHubResult<Vec<RepositoryData>> {
        let script = self.script();
        script.authorize_user()?;
        Ok(script.repositories.clone())
    }

    async fn list_installation_repositories(
        &self,
        _token: &str,
    ) -> GitHubResult<Vec<RepositoryData>> {
        Ok(self.script().installation_repositories.clone())
    }

    async fn rate_limit(&self, _token: &str) -> GitHubResult<Value> {
        self.script().authorize()?;
        Ok(json!({ "limit": 5000, "remaining": 4999 }))
    }

    async fn repository(&self, access: RepositoryAccess<'_>) -> GitHubResult<RepositoryData> {
        let script = self.script();
        let mut repositories = script.repositories.iter();
        repositories
            .find(|r| r.full_name == access.full_name)
            .cloned()
            .ok_or_else(|| not_found(access.full_name))
    }

    async fn file_content(
        &self,
        _access: RepositoryAccess<'_>,
        path: &str,
    ) -> GitHubResult<String> {
        self.script().files.get(path).cloned().ok_or_else(|| not_found(path))
    }

    async fn tree(
        &self,
        _access: RepositoryAccess<'_>,
        _branch: &str,
    ) -> GitHubResult<Vec<TreeEntry>> {
        Ok(self.script().tree.clone())
    }

    async fn issues(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<Issue>> {
        let script = self.script();
        if script.issues_fail {
            return Err(anyhow::anyhow!("issues API is down").into());
        }
        let repository_id = access.repository_id;
        Ok(script.issues.iter().cloned().map(|i| Issue { repository_id, ..i }).collect())
    }

    async fn issue(
        &self,
        access: RepositoryAccess<'_>,
        number: i64,
    ) -> GitHubResult<IssueOrPullRequest> {
        let script = self.script();
        if script.pull_requests.iter().any(|p| p.number == number) {
            return Ok(IssueOrPullRequest::PullRequest);
        }
        let issue = script.issues.iter().find(|i| i.number == number).cloned();
        let repository_id = access.repository_id;
        issue
            .map(|i| IssueOrPullRequest::Issue(Box::new(Issue { repository_id, ..i })))
            .ok_or_else(|| not_found(number))
    }

    async fn pull_requests(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<PullRequest>> {
        let repository_id = access.repository_id;
        let prs = self.script().pull_requests.clone();
        Ok(prs.into_iter().map(|p| PullRequest { repository_id, ..p }).collect())
    }

    async fn pull_request(
        &self,
        access: RepositoryAccess<'_>,
        number: i64,
    ) -> GitHubResult<PullRequest> {
        let prs = self.pull_requests(access).await?;
        prs.into_iter().find(|p| p.number == number).ok_or_else(|| not_found(number))
    }

    async fn milestones(&self, access: RepositoryAccess<'_>) -> GitHubResult<Vec<Milestone>> {
        let repository_id = access.repository_id;
        let milestones = self.script().milestones.clone();
        Ok(milestones.into_iter().map(|m| Milestone { repository_id, ..m }).collect())
    }

    async fn has_releases(&self, _access: RepositoryAccess<'_>) -> GitHubResult<bool> {
        Ok(self.script().has_releases)
    }

    async fn vulnerabilities(&self, _access: RepositoryAccess<'_>) -> GitHubResult<Option<Value>> {
        Ok(self.script().vulnerabilities.clone())
    }
}

#[async_trait]
impl GitHubAppAuth for FakeGitHub {
    async fn installation_token(
        &self,
        _app_id: &str,
        installation_id: &str,
        _private_key_pem: &str,
    ) -> GitHubResult<String> {
        self.script().authorize_app()?;
        Ok(format!("ghs_inst_{installation_id}"))
    }

    async fn convert_manifest_code(&self, _code: &str) -> GitHubResult<AppCredentials> {
        let script = self.script();
        script.authorize_app()?;
        Ok(script.app_credentials.clone())
    }
}
