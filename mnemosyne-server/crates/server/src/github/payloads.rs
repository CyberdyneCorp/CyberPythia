//! The parts of GitHub's JSON that are used, and their translation into entities.

use std::collections::BTreeSet;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mnemosyne_core::domain::entities::{Issue, Milestone, PullRequest, Timestamp};
use mnemosyne_core::domain::enums::{IssueState, PullRequestState, RepositoryVisibility};
use mnemosyne_core::ports::{IssueOrPullRequest, RepositoryData, TreeEntry};
use serde::Deserialize;
use serde::de::IgnoredAny;
use uuid::Uuid;

const BINARY_EXTENSIONS: [&str; 55] = [
    "png", "jpg", "jpeg", "gif", "ico", "pdf", "zip", "tar", "gz", "whl", "so", "dylib", "dll",
    "exe", "bin", "woff", "woff2", "ttf", "eot", "mp3", "mp4", "webm", "sqlite", "db", "pyc",
    "jar", "class", "glb", "gltf", "wasm", "obj", "stl", "fbx", "blend", "3ds", "dae", "bmp",
    "tiff", "tif", "webp", "svgz", "wav", "ogg", "avi", "mov", "7z", "rar", "bz2", "xz", "zst",
    "onnx", "pt", "pth", "npy", "npz",
];

#[derive(Deserialize)]
pub struct Account {
    pub login: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

#[derive(Deserialize)]
pub struct RepositoryPayload {
    id: i64,
    full_name: String,
    description: Option<String>,
    visibility: Option<RepositoryVisibility>,
    #[serde(default)]
    private: bool,
    default_branch: Option<String>,
    language: Option<String>,
    #[serde(default)]
    archived: bool,
    updated_at: Option<Timestamp>,
    pub owner: Option<Account>,
}

impl From<RepositoryPayload> for RepositoryData {
    fn from(r: RepositoryPayload) -> Self {
        let implied =
            if r.private { RepositoryVisibility::Private } else { RepositoryVisibility::Public };
        Self {
            github_id: r.id,
            full_name: r.full_name,
            description: r.description,
            visibility: r.visibility.unwrap_or(implied),
            default_branch: r.default_branch.unwrap_or_else(|| "main".to_owned()),
            primary_language: r.language,
            archived: r.archived,
            updated_at: r.updated_at,
        }
    }
}

#[derive(Deserialize)]
pub struct InstallationPayload {
    #[serde(default)]
    pub repositories: Vec<RepositoryPayload>,
}

#[derive(Deserialize)]
pub struct FilePayload {
    encoding: Option<String>,
    content: Option<String>,
}

impl FilePayload {
    /// The text of the file. Bytes that are not UTF-8 are replaced.
    pub fn into_text(self) -> anyhow::Result<String> {
        let content = self.content.unwrap_or_default();
        if self.encoding.as_deref() != Some("base64") {
            return Ok(content);
        }
        let encoded: Vec<u8> = content.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        Ok(String::from_utf8_lossy(&STANDARD.decode(encoded)?).into_owned())
    }
}

#[derive(Deserialize)]
pub struct TreePayload {
    #[serde(default)]
    tree: Vec<TreeNode>,
}

#[derive(Deserialize)]
struct TreeNode {
    path: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    sha: String,
    #[serde(default)]
    size: i64,
}

impl TreePayload {
    pub fn into_files(self) -> Vec<TreeEntry> {
        let files = self.tree.into_iter().filter(|node| node.kind == "blob");
        files
            .map(|node| TreeEntry {
                is_binary: is_binary(&node.path),
                path: node.path,
                sha: node.sha,
                size: node.size,
            })
            .collect()
    }
}

fn is_binary(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        BINARY_EXTENSIONS.contains(&extension.to_lowercase().as_str())
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Label {
    Object { name: String },
    Text(String),
}

#[derive(Deserialize)]
struct Titled {
    title: Option<String>,
}

#[derive(Deserialize)]
pub struct IssuePayload {
    id: i64,
    number: i64,
    title: String,
    body: Option<String>,
    state: IssueState,
    user: Option<Account>,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(default)]
    assignees: Vec<Account>,
    milestone: Option<Titled>,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
    closed_at: Option<Timestamp>,
    #[serde(default)]
    comments: i64,
    /// Present on pull requests, which GitHub also lists as issues.
    pull_request: Option<IgnoredAny>,
}

impl IssuePayload {
    pub fn into_entity(self, repository_id: Uuid) -> IssueOrPullRequest {
        if self.pull_request.is_some() {
            return IssueOrPullRequest::PullRequest;
        }
        let label = |label| match label {
            Label::Object { name } | Label::Text(name) => name,
        };
        IssueOrPullRequest::Issue(Box::new(Issue {
            id: Uuid::new_v4(),
            repository_id,
            github_issue_id: self.id,
            number: self.number,
            title: self.title,
            body: self.body,
            state: self.state,
            author: self.user.map(|user| user.login),
            labels: self.labels.into_iter().map(label).collect(),
            assignees: self.assignees.into_iter().map(|user| user.login).collect(),
            milestone: self.milestone.and_then(|milestone| milestone.title),
            created_at: self.created_at,
            updated_at: self.updated_at,
            closed_at: self.closed_at,
            comments_count: self.comments,
            first_response_at: None,
            reopened_count: 0,
        }))
    }
}

#[derive(Deserialize)]
pub struct ReviewPayload {
    user: Option<Account>,
    state: Option<String>,
    submitted_at: Option<Timestamp>,
}

#[derive(Deserialize)]
pub struct PullRequestPayload {
    id: i64,
    pub number: i64,
    title: String,
    body: Option<String>,
    state: PullRequestState,
    user: Option<Account>,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
    closed_at: Option<Timestamp>,
    merged_at: Option<Timestamp>,
    #[serde(default)]
    changed_files: i64,
    #[serde(default)]
    additions: i64,
    #[serde(default)]
    deletions: i64,
}

impl PullRequestPayload {
    /// `reviews` are in the order they were submitted.
    pub fn into_entity(self, repository_id: Uuid, reviews: Vec<ReviewPayload>) -> PullRequest {
        let merged = self.merged_at.is_some();
        let first_review_at = reviews.iter().filter_map(|review| review.submitted_at).min();
        let review_decision = reviews.last().and_then(|review| review.state.clone());
        let reviewers: BTreeSet<String> =
            reviews.into_iter().filter_map(|review| Some(review.user?.login)).collect();
        PullRequest {
            id: Uuid::new_v4(),
            repository_id,
            github_pr_id: self.id,
            number: self.number,
            title: self.title,
            body: self.body,
            state: if merged { PullRequestState::Merged } else { self.state },
            merged,
            author: self.user.map(|user| user.login),
            reviewers: reviewers.into_iter().collect(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            closed_at: self.closed_at,
            merged_at: self.merged_at,
            first_review_at,
            changed_files: self.changed_files,
            additions: self.additions,
            deletions: self.deletions,
            review_decision,
        }
    }
}

#[derive(Deserialize)]
pub struct MilestonePayload {
    number: i64,
    #[serde(default)]
    title: String,
    state: Option<String>,
    due_on: Option<Timestamp>,
    #[serde(default)]
    open_issues: i64,
    #[serde(default)]
    closed_issues: i64,
    updated_at: Option<Timestamp>,
}

impl MilestonePayload {
    pub fn into_entity(self, repository_id: Uuid) -> Milestone {
        Milestone {
            id: Uuid::new_v4(),
            repository_id,
            number: self.number,
            title: self.title,
            state: self.state.unwrap_or_else(|| "open".to_owned()),
            due_on: self.due_on,
            open_issues: self.open_issues,
            closed_issues: self.closed_issues,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Deserialize)]
pub struct AlertPayload {
    security_advisory: Option<Advisory>,
}

#[derive(Deserialize)]
struct Advisory {
    severity: Option<String>,
}

impl AlertPayload {
    pub fn has_severity(&self, severity: &str) -> bool {
        let advisory = self.security_advisory.as_ref();
        advisory.and_then(|advisory| advisory.severity.as_deref()) == Some(severity)
    }
}
