//! The error format of the REST API: `{"error": {"code", "message", "correlation_id"}}`.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mnemosyne_core::AppError;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    correlation_id: String,
    retry_after_seconds: Option<u64>,
}

#[derive(Serialize, ToSchema)]
pub struct ErrorResponse {
    pub error: ErrorDetail,
}

#[derive(Serialize, ToSchema)]
pub struct ErrorDetail {
    /// Stable identifier of the kind of error.
    pub code: &'static str,
    pub message: String,
    /// Finds the matching entry in the server log.
    pub correlation_id: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            correlation_id: Uuid::new_v4().simple().to_string(),
            retry_after_seconds: None,
        }
    }

    pub fn unauthenticated(message: &str) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthenticated", message)
    }

    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "validation_error", message)
    }

    pub fn unavailable(message: &str) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "upstream_unavailable", message)
    }

    pub fn rate_limited(limit: impl std::fmt::Display, retry_after_seconds: u64) -> Self {
        let message = format!("rate limit exceeded: {limit}");
        Self {
            retry_after_seconds: Some(retry_after_seconds),
            ..Self::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited", message)
        }
    }

    /// Log the cause, which may hold internal details, and answer without it.
    fn hiding(self, cause: &AppError) -> Self {
        tracing::error!(correlation_id = %self.correlation_id, error = ?cause, "request failed");
        self
    }
}

impl From<AppError> for ApiError {
    fn from(error: AppError) -> Self {
        let message = error.to_string();
        let conflict = |code, message| Self::new(StatusCode::CONFLICT, code, message);
        let refused = |code| Self::new(StatusCode::BAD_REQUEST, code, message.clone());
        match &error {
            AppError::UnknownResource(_) | AppError::ContentUnavailable(_) => {
                Self::not_found(message)
            }
            AppError::SyncAlreadyRunning(name) => {
                conflict("sync_already_running", format!("a sync is already running for {name}"))
            }
            AppError::NotSynced(_) => conflict("repository_not_synced", message),
            AppError::SourceNotIndexed(_) => conflict("source_not_indexed", message),
            AppError::MissingPermissions(_) => refused("missing_permissions"),
            AppError::InvalidCredential(_) => refused("invalid_credential"),
            AppError::InvalidArgument(_) | AppError::InvalidState(_) => {
                refused("application_error")
            }
            AppError::GitHub(_) => Self::unavailable("the request to GitHub failed").hiding(&error),
            AppError::Internal(_) => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "an internal error occurred",
            )
            .hiding(&error),
        }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        AppError::from(error).into()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let error = ErrorDetail {
            code: self.code,
            message: self.message,
            correlation_id: self.correlation_id,
        };
        let mut response = (self.status, axum::Json(ErrorResponse { error })).into_response();
        let headers = response.headers_mut();
        if self.status == StatusCode::UNAUTHORIZED {
            headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(seconds) = self.retry_after_seconds {
            headers.insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}
