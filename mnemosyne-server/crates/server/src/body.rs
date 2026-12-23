//! Reading of request bodies from anyone, without letting them use up the memory.
//!
//! All roles share one process, so clients that send large bodies slowly could stop everything.
//! Such bodies share a budget, and have to arrive in time.

use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody, to_bytes};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tokio::sync::Semaphore;
use tokio::time::timeout;

const TIMEOUT: Duration = Duration::from_secs(10);
/// How many bytes may be waited for at once.
const BUDGET: usize = 64 * 1024 * 1024;

static AVAILABLE: Semaphore = Semaphore::const_new(BUDGET);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyError {
    TooLarge,
    TimedOut,
}

/// The whole body, if it has at most `max_bytes`.
pub async fn read(body: Body, max_bytes: usize) -> Result<Bytes, BodyError> {
    let declared =
        body.size_hint().upper().map(|bytes| usize::try_from(bytes).unwrap_or(usize::MAX));
    let expected = declared.unwrap_or(max_bytes);
    if expected > max_bytes {
        return Err(BodyError::TooLarge);
    }
    let permits = u32::try_from(expected.min(BUDGET)).unwrap_or(u32::MAX);
    let read = async {
        let _reserved = AVAILABLE.acquire_many(permits).await;
        to_bytes(body, max_bytes).await
    };
    match timeout(TIMEOUT, read).await {
        Ok(read) => read.map_err(|_| BodyError::TooLarge),
        Err(_) => Err(BodyError::TimedOut),
    }
}

/// Middleware that reads the body before the handler runs.
pub async fn buffered(State(max_bytes): State<usize>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    match read(body, max_bytes).await {
        Ok(body) => next.run(Request::from_parts(parts, Body::from(body))).await,
        Err(error) => error.into_response(),
    }
}

impl IntoResponse for BodyError {
    fn into_response(self) -> Response {
        match self {
            Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "payload too large").into_response(),
            Self::TimedOut => {
                (StatusCode::REQUEST_TIMEOUT, "the body did not arrive in time").into_response()
            }
        }
    }
}
