//! Errors the interfaces translate into status codes.

use crate::domain::signed_state::InvalidState;
use crate::ports::GitHubError;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// GitHub rejected the credential; nothing was stored.
    #[error("{0}")]
    InvalidCredential(String),
    #[error("credential is missing required permissions: {}", .0.join(", "))]
    MissingPermissions(Vec<&'static str>),
    #[error("{0}")]
    UnknownResource(String),
    #[error("{0}")]
    NotSynced(String),
    /// Holds the repository's full name.
    #[error("{0}")]
    SyncAlreadyRunning(String),
    #[error("{0}")]
    SourceNotIndexed(String),
    #[error("{0}")]
    ContentUnavailable(String),
    #[error("{0}")]
    InvalidArgument(String),
    #[error(transparent)]
    InvalidState(#[from] InvalidState),
    #[error(transparent)]
    GitHub(#[from] GitHubError),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    /// Whether a use case refused the request, as opposed to something breaking.
    pub fn is_refusal(&self) -> bool {
        !matches!(self, Self::GitHub(_) | Self::Internal(_))
    }

    pub(crate) fn repository_not_indexed(full_name: &str) -> Self {
        Self::UnknownResource(format!("repository '{full_name}' is not indexed"))
    }
}
