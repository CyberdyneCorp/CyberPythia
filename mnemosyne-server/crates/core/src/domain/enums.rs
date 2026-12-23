//! Closed vocabularies shared by the database, the REST API and MCP.

/// Define an enum stored and transmitted as fixed strings.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl std::str::FromStr for $name {
            type Err = UnknownValue;

            fn from_str(text: &str) -> Result<Self, UnknownValue> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(UnknownValue { kind: stringify!($name), value: text.to_owned() }),
                }
            }
        }
    };
}

/// A string outside the vocabulary of the enum it was parsed as.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("'{value}' is not a valid {kind}")]
pub struct UnknownValue {
    pub kind: &'static str,
    pub value: String,
}

string_enum!(RepositoryVisibility { Public = "public", Private = "private", Internal = "internal" });

string_enum!(
    /// What a sync may capture. Each mode includes everything the previous one does.
    IndexingMode {
        DocsOnly = "docs_only",
        ProjectIntelligence = "project_intelligence",
        CodeMetadata = "code_metadata",
        CodeContext = "code_context",
        FullContext = "full_context",
    }
);

impl IndexingMode {
    pub const fn includes_issues_and_prs(self) -> bool {
        !matches!(self, Self::DocsOnly)
    }

    pub const fn includes_file_tree(self) -> bool {
        matches!(self, Self::CodeMetadata | Self::CodeContext | Self::FullContext)
    }

    pub const fn includes_source_code(self) -> bool {
        matches!(self, Self::CodeContext | Self::FullContext)
    }
}

string_enum!(ChunkType {
    Function = "function",
    Method = "method",
    Class = "class",
    Interface = "interface",
    Struct = "struct",
    Module = "module",
    Window = "window",
});

string_enum!(DocumentType {
    Readme = "README",
    Docs = "DOCS",
    OpenSpec = "OPENSPEC",
    Architecture = "ARCHITECTURE",
    Security = "SECURITY",
    Changelog = "CHANGELOG",
    Contributing = "CONTRIBUTING",
    Roadmap = "ROADMAP",
    GenericMarkdown = "GENERIC_MARKDOWN",
});

string_enum!(IssueState { Open = "open", Closed = "closed" });
string_enum!(PullRequestState { Open = "open", Closed = "closed", Merged = "merged" });

string_enum!(SyncStatus {
    Pending = "pending",
    Running = "running",
    Succeeded = "succeeded",
    Failed = "failed",
    Degraded = "degraded",
});

string_enum!(SyncStep {
    Metadata = "metadata",
    Docs = "docs",
    OpenSpec = "openspec",
    Issues = "issues",
    PullRequests = "pull_requests",
    FileTree = "file_tree",
    SourceCode = "source_code",
    Embeddings = "embeddings",
    Metrics = "metrics",
});

impl SyncStep {
    /// Best-effort steps enrich search; their failure degrades a job instead of failing it.
    pub const fn is_best_effort(self) -> bool {
        matches!(self, Self::SourceCode | Self::Embeddings)
    }
}

string_enum!(EmbeddingStatus { Pending = "pending", Embedded = "embedded", Skipped = "skipped" });
string_enum!(OpenSpecStatus { Active = "active", Archived = "archived", Unknown = "unknown" });

string_enum!(ConnectionStatus {
    Active = "active",
    Broken = "broken",
    Disabled = "disabled",
    PendingInstallation = "pending_installation",
    Deleting = "deleting",
});

string_enum!(ConnectionKind { Pat = "pat", GitHubApp = "github_app" });

string_enum!(WebhookIntent {
    SyncRepository = "sync_repository",
    SyncIssue = "sync_issue",
    SyncPullRequest = "sync_pull_request",
    UpdateRepository = "update_repository",
    RemoveRepository = "remove_repository",
    ReconcileInstallation = "reconcile_installation",
    Ignore = "ignore",
});
