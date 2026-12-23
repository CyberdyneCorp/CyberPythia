//! Stored entities.

use chrono::{DateTime, NaiveDate, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::enums::{
    ChunkType, ConnectionKind, ConnectionStatus, DocumentType, EmbeddingStatus, IndexingMode,
    IssueState, OpenSpecStatus, PullRequestState, RepositoryVisibility, SyncStatus, SyncStep,
};
use super::full_name::RepositoryFullName;
use super::text::round1;

pub type Timestamp = DateTime<Utc>;

/// The current time with the microsecond precision PostgreSQL stores.
pub fn now() -> Timestamp {
    Utc::now().trunc_subsecs(6)
}

/// Seconds from `start` to `end`, with microsecond precision.
pub fn seconds_between(start: Timestamp, end: Timestamp) -> f64 {
    let micros = (end - start).num_microseconds().unwrap_or(i64::MAX);
    micros as f64 / 1e6
}

/// ISO 8601 as Python's `datetime.isoformat()` writes it (`+00:00`, optional microseconds).
pub fn iso_format(at: Timestamp) -> String {
    let format = if at.timestamp_subsec_micros() == 0 { "%FT%T+00:00" } else { "%FT%T%.6f+00:00" };
    at.format(format).to_string()
}

/// Whether more than `threshold_days` whole days passed since `reference`.
fn is_older_than(reference: Option<Timestamp>, now: Timestamp, threshold_days: i64) -> bool {
    reference.is_some_and(|at| (now - at).num_days() > threshold_days)
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentMemory {
    pub id: Uuid,
    pub content: String,
    pub kind: String,
    pub author: String,
    pub created_at: Timestamp,
    /// Set for repository memories.
    pub repository_id: Option<Uuid>,
    /// Set for organization memories.
    pub organization: Option<String>,
}

/// A bearer credential issued by Mnemosyne. Only its hash is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiKey {
    pub id: Uuid,
    pub label: String,
    pub prefix: String,
    pub key_hash: String,
    pub created_by: String,
    pub created_at: Timestamp,
    pub expires_at: Option<Timestamp>,
    pub revoked: bool,
    /// Lower-case organization logins. `None` = every organization.
    pub allowed_organizations: Option<Vec<String>>,
}

impl ApiKey {
    pub fn is_valid(&self, now: Timestamp) -> bool {
        !self.revoked && self.expires_at.is_none_or(|at| at > now)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditRecord {
    pub id: Uuid,
    /// Caller subject, or `anonymous`.
    pub subject: String,
    pub client_id: Option<String>,
    pub operation: String,
    pub target: Option<String>,
    /// `ok` or `denied`.
    pub outcome: String,
    pub occurred_at: Timestamp,
}

/// Curated context for one task, assembled from everything indexed.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextPack {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub query: String,
    pub mode: IndexingMode,
    pub content: ContextPackContent,
    pub sync_timestamp: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
}

/// The part of a context pack stored as JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextPackContent {
    pub repository_summary: String,
    pub relevant_docs: Vec<DocRef>,
    pub relevant_openspec_changes: Vec<OpenSpecRef>,
    pub relevant_issues: Vec<WorkItemRef>,
    pub relevant_pull_requests: Vec<WorkItemRef>,
    pub relevant_files: Vec<FileRef>,
    pub source_chunks: Vec<SourceChunkRef>,
    pub risks: Vec<String>,
    pub suggested_next_steps: Vec<String>,
    /// Content the indexing mode does not capture.
    pub excluded_categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocRef {
    pub path: String,
    pub title: String,
    pub doc_type: String,
    pub score: f64,
    pub excerpt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenSpecRef {
    pub change_id: String,
    pub path: String,
    pub status: String,
    pub score: f64,
}

/// An issue or a pull request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkItemRef {
    pub number: i64,
    pub title: String,
    pub state: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRef {
    pub path: String,
    pub kind: Option<String>,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceChunkRef {
    pub path: String,
    pub symbol_name: Option<String>,
    pub chunk_type: String,
    pub start_line: i32,
    pub end_line: i32,
    pub score: f64,
    pub excerpt: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub path: String,
    pub kind: DocumentType,
    pub title: String,
    /// `None` when the document is quarantined because it contains secrets.
    pub content: Option<String>,
    pub content_hash: String,
    pub last_commit_sha: Option<String>,
    pub quarantined: bool,
    pub embedding_status: EmbeddingStatus,
    pub captured_at: Option<Timestamp>,
}

impl Document {
    pub fn is_embeddable(&self) -> bool {
        !self.quarantined && self.content.is_some()
    }
}

/// An encrypted GitHub credential: an access token or a GitHub App installation.
#[derive(Debug, Clone, PartialEq)]
pub struct GitHubConnection {
    pub id: Uuid,
    pub owner: String,
    pub owner_type: String,
    pub kind: ConnectionKind,
    pub encrypted_token: Option<Vec<u8>>,
    /// Last four characters of the token, the only part ever shown.
    pub token_hint: String,
    pub app_id: Option<String>,
    pub installation_id: Option<String>,
    pub encrypted_private_key: Option<Vec<u8>>,
    pub encrypted_webhook_secret: Option<Vec<u8>>,
    pub permissions: Vec<String>,
    pub status: ConnectionStatus,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

pub const REQUIRED_PERMISSIONS: [&str; 4] = ["contents", "issues", "metadata", "pull_requests"];

/// Required permissions missing from `granted`, in alphabetical order.
pub fn missing_permissions(granted: &[String]) -> Vec<&'static str> {
    REQUIRED_PERMISSIONS.into_iter().filter(|p| !granted.iter().any(|g| g == p)).collect()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Issue {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub github_issue_id: i64,
    pub number: i64,
    pub title: String,
    pub body: Option<String>,
    pub state: IssueState,
    pub author: Option<String>,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub milestone: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub closed_at: Option<Timestamp>,
    pub comments_count: i64,
    pub first_response_at: Option<Timestamp>,
    pub reopened_count: i64,
}

impl Issue {
    pub fn first_response_seconds(&self) -> Option<f64> {
        Some(seconds_between(self.created_at?, self.first_response_at?))
    }

    /// Defined only for closed issues.
    pub fn resolution_seconds(&self) -> Option<f64> {
        if self.state != IssueState::Closed {
            return None;
        }
        Some(seconds_between(self.created_at?, self.closed_at?))
    }

    pub fn age_seconds(&self, now: Timestamp) -> Option<f64> {
        Some(seconds_between(self.created_at?, now))
    }

    pub fn is_stale(&self, now: Timestamp, threshold_days: i64) -> bool {
        self.state == IssueState::Open
            && is_older_than(self.updated_at.or(self.created_at), now, threshold_days)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PullRequest {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub github_pr_id: i64,
    pub number: i64,
    pub title: String,
    pub body: Option<String>,
    pub state: PullRequestState,
    pub merged: bool,
    pub author: Option<String>,
    pub reviewers: Vec<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub closed_at: Option<Timestamp>,
    pub merged_at: Option<Timestamp>,
    pub first_review_at: Option<Timestamp>,
    pub changed_files: i64,
    pub additions: i64,
    pub deletions: i64,
    pub review_decision: Option<String>,
}

impl PullRequest {
    /// Defined only for merged pull requests.
    pub fn time_to_merge_seconds(&self) -> Option<f64> {
        if !self.merged {
            return None;
        }
        Some(seconds_between(self.created_at?, self.merged_at?))
    }

    pub fn time_to_first_review_seconds(&self) -> Option<f64> {
        Some(seconds_between(self.created_at?, self.first_review_at?))
    }

    pub fn total_changed_lines(&self) -> i64 {
        self.additions + self.deletions
    }

    pub fn is_stale(&self, now: Timestamp, threshold_days: i64) -> bool {
        self.state == PullRequestState::Open
            && is_older_than(self.updated_at.or(self.created_at), now, threshold_days)
    }
}

/// One row per repository and UTC day.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsSnapshot {
    pub repository_id: Uuid,
    pub captured_on: NaiveDate,
    pub captured_at: Timestamp,
    pub open_issues: i64,
    pub closed_issues: i64,
    pub open_prs: i64,
    pub merged_prs: i64,
    pub median_cycle_seconds: Option<f64>,
    pub health_overall: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Milestone {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub number: i64,
    pub title: String,
    pub state: String,
    pub due_on: Option<Timestamp>,
    pub open_issues: i64,
    pub closed_issues: i64,
    pub updated_at: Option<Timestamp>,
}

impl Milestone {
    pub fn total_issues(&self) -> i64 {
        self.open_issues + self.closed_issues
    }

    pub fn percent_complete(&self) -> Option<f64> {
        let total = self.total_issues();
        (total != 0).then(|| round1(100.0 * self.closed_issues as f64 / total as f64))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenSpecChange {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub change_id: String,
    pub path: String,
    pub status: OpenSpecStatus,
    pub proposal: Option<String>,
    pub design: Option<String>,
    pub tasks: Option<String>,
    pub affected_specs: Vec<String>,
    pub content_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Organization {
    pub login: String,
    pub sync_enabled: bool,
}

/// One row per repository and UTC day.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadinessSnapshot {
    pub repository_id: Uuid,
    pub captured_on: NaiveDate,
    pub captured_at: Timestamp,
    pub gate: String,
}

/// Order of the readiness gates; a drop is a regression.
pub fn gate_rank(gate: &str) -> Option<u8> {
    match gate {
        "MVP" => Some(0),
        "READY" => Some(1),
        "DONE" => Some(2),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Repository {
    pub id: Uuid,
    pub connection_id: Uuid,
    pub github_id: i64,
    pub full_name: RepositoryFullName,
    pub description: Option<String>,
    pub visibility: RepositoryVisibility,
    pub default_branch: String,
    pub primary_language: Option<String>,
    pub archived: bool,
    pub github_updated_at: Option<Timestamp>,
    pub enabled: bool,
    pub indexing_mode: IndexingMode,
    pub last_synced_at: Option<Timestamp>,
}

impl Repository {
    pub fn is_synced(&self) -> bool {
        self.last_synced_at.is_some()
    }

    pub fn last_activity(&self) -> Option<Timestamp> {
        self.github_updated_at.or(self.last_synced_at)
    }

    pub fn enable(&mut self, mode: IndexingMode) {
        self.enabled = true;
        self.indexing_mode = mode;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceChunk {
    pub id: Uuid,
    pub file_id: Uuid,
    pub repository_id: Uuid,
    pub chunk_type: ChunkType,
    pub symbol_name: Option<String>,
    pub start_line: i32,
    pub end_line: i32,
    pub content: String,
    pub content_hash: String,
    pub embedded: bool,
}

/// A chunk without its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Symbol {
    pub symbol_name: Option<String>,
    pub chunk_type: ChunkType,
    pub file_id: Uuid,
    pub start_line: i32,
    pub end_line: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceFile {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub path: String,
    pub extension: Option<String>,
    pub language: Option<String>,
    pub size_bytes: i64,
    pub sha: String,
    pub is_binary: bool,
    pub is_important: bool,
    pub important_kind: Option<String>,
    pub last_seen_at: Option<Timestamp>,
    pub content: Option<String>,
    pub content_captured: bool,
    pub content_hash: Option<String>,
    pub quarantined: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncStepResult {
    pub step: SyncStep,
    pub status: SyncStatus,
    pub error: Option<String>,
    pub items_processed: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncJob {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub mode: IndexingMode,
    pub status: SyncStatus,
    pub steps: Vec<SyncStepResult>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub triggered_by: Option<String>,
}

impl SyncJob {
    pub fn new(repository_id: Uuid, mode: IndexingMode, triggered_by: Option<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            repository_id,
            mode,
            status: SyncStatus::Pending,
            steps: Vec::new(),
            started_at: None,
            finished_at: None,
            triggered_by,
        }
    }

    pub fn steps_for_mode(mode: IndexingMode) -> Vec<SyncStep> {
        let mut steps = vec![SyncStep::Metadata, SyncStep::Docs, SyncStep::OpenSpec];
        if mode.includes_issues_and_prs() {
            steps.extend([SyncStep::Issues, SyncStep::PullRequests]);
        }
        if mode.includes_file_tree() {
            steps.push(SyncStep::FileTree);
        }
        if mode.includes_source_code() {
            steps.push(SyncStep::SourceCode);
        }
        steps.extend([SyncStep::Embeddings, SyncStep::Metrics]);
        steps
    }

    pub fn plan(&mut self) {
        self.steps = Self::steps_for_mode(self.mode)
            .into_iter()
            .map(|step| SyncStepResult {
                step,
                status: SyncStatus::Pending,
                error: None,
                items_processed: 0,
            })
            .collect();
    }

    pub fn start(&mut self, at: Timestamp) {
        self.status = SyncStatus::Running;
        self.started_at = Some(at);
    }

    /// Record the outcome of a planned step: items processed, or the error text.
    pub fn record_step(&mut self, step: SyncStep, outcome: Result<i64, String>) {
        let Some(result) = self.steps.iter_mut().find(|r| r.step == step) else { return };
        match outcome {
            Ok(items) => {
                result.status = SyncStatus::Succeeded;
                result.error = None;
                result.items_processed = items;
            }
            Err(error) => {
                result.status = SyncStatus::Failed;
                result.error = Some(error);
                result.items_processed = 0;
            }
        }
    }

    /// An essential failure fails the job; a best-effort failure only degrades it.
    pub fn finish(&mut self, at: Timestamp) {
        self.finished_at = Some(at);
        let failed = |r: &&SyncStepResult| r.status == SyncStatus::Failed;
        self.status = if self.steps.iter().filter(failed).any(|r| !r.step.is_best_effort()) {
            SyncStatus::Failed
        } else if self.steps.iter().any(|r| failed(&r)) {
            SyncStatus::Degraded
        } else {
            SyncStatus::Succeeded
        };
    }

    /// The job could not run at all, for example without a usable credential.
    pub fn fail(&mut self, at: Timestamp) {
        self.finished_at = Some(at);
        self.status = SyncStatus::Failed;
    }

    /// Whether `last_synced_at` may advance.
    pub fn essential_succeeded(&self) -> bool {
        self.steps
            .iter()
            .filter(|r| !r.step.is_best_effort())
            .all(|r| r.status == SyncStatus::Succeeded)
    }
}

/// History entry of a scheduled run.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncRun {
    pub id: Uuid,
    pub trigger: String,
    pub started_at: Timestamp,
    pub finished_at: Timestamp,
    pub discovered: i64,
    pub newly_enabled: i64,
    pub skipped_archived: i64,
    pub enqueued: i64,
    pub skipped: i64,
    pub failed: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WebhookDelivery {
    pub id: Uuid,
    /// GitHub's delivery id, used to ignore repeated deliveries.
    pub delivery_id: String,
    pub event: String,
    pub action: Option<String>,
    pub repository_full_name: Option<String>,
    /// `processed`, `ignored`, `duplicate` or `error`.
    pub outcome: String,
    pub received_at: Timestamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(mode: IndexingMode) -> SyncJob {
        let mut job = SyncJob::new(Uuid::nil(), mode, None);
        job.plan();
        for step in SyncJob::steps_for_mode(mode) {
            job.record_step(step, Ok(1));
        }
        job
    }

    #[test]
    fn plans_steps_by_mode() {
        use SyncStep::{Docs, Embeddings, Metadata, Metrics, OpenSpec};
        assert_eq!(
            SyncJob::steps_for_mode(IndexingMode::DocsOnly),
            [Metadata, Docs, OpenSpec, Embeddings, Metrics]
        );
        assert_eq!(SyncJob::steps_for_mode(IndexingMode::FullContext).len(), 9);
    }

    #[test]
    fn classifies_the_outcome_of_a_job() {
        let mut ok = job(IndexingMode::CodeContext);
        ok.finish(Utc::now());
        assert_eq!((ok.status, ok.essential_succeeded()), (SyncStatus::Succeeded, true));

        let mut degraded = job(IndexingMode::CodeContext);
        degraded.record_step(SyncStep::Embeddings, Err("quota".into()));
        degraded.finish(Utc::now());
        assert_eq!((degraded.status, degraded.essential_succeeded()), (SyncStatus::Degraded, true));

        let mut failed = job(IndexingMode::CodeContext);
        failed.record_step(SyncStep::Issues, Err("502".into()));
        failed.finish(Utc::now());
        assert_eq!((failed.status, failed.essential_succeeded()), (SyncStatus::Failed, false));
    }

    #[test]
    fn formats_dates_like_python() {
        let at: Timestamp = "2026-07-10T12:00:00Z".parse().unwrap();
        assert_eq!(iso_format(at), "2026-07-10T12:00:00+00:00");
        let at: Timestamp = "2026-07-10T12:00:00.0123Z".parse().unwrap();
        assert_eq!(iso_format(at), "2026-07-10T12:00:00.012300+00:00");
    }
}
