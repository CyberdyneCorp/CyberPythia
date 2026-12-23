//! GitHub webhook signatures and routing.

use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;

use super::enums::WebhookIntent;

/// A delivery GitHub sent, after its signature was checked.
#[derive(Debug, Clone, PartialEq)]
pub struct WebhookEvent {
    pub delivery_id: String,
    pub event: String,
    pub action: Option<String>,
    pub installation_id: Option<String>,
    pub repository_full_name: Option<String>,
    pub payload: Value,
}

impl WebhookEvent {
    pub fn issue_number(&self) -> Option<i64> {
        self.payload["issue"]["number"].as_i64()
    }

    pub fn pull_request_number(&self) -> Option<i64> {
        ["pull_request", "issue"].iter().find_map(|key| self.payload[key]["number"].as_i64())
    }
}

/// The value GitHub sends in `X-Hub-Signature-256`.
pub fn signature(secret: &str, body: &[u8]) -> String {
    format!("sha256={}", hex::encode(mac(secret, body).finalize().into_bytes()))
}

/// Constant-time check of a delivered signature.
pub fn verify_signature(secret: &str, body: &[u8], header: Option<&str>) -> bool {
    header
        .and_then(|value| value.strip_prefix("sha256="))
        .and_then(|digest| hex::decode(digest).ok())
        .is_some_and(|digest| mac(secret, body).verify_slice(&digest).is_ok())
}

fn mac(secret: &str, body: &[u8]) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(body);
    mac
}

/// What a delivery asks Mnemosyne to do.
pub fn route(event: &WebhookEvent) -> WebhookIntent {
    let only_with = |number: Option<i64>, intent| match number {
        Some(n) if n != 0 => intent,
        _ => WebhookIntent::Ignore,
    };
    match event.event.as_str() {
        "push" => WebhookIntent::SyncRepository,
        // GitHub sends comments on pull requests as issue comments.
        "issue_comment" if event.payload["issue"].get("pull_request").is_some() => {
            WebhookIntent::SyncPullRequest
        }
        "issues" | "issue_comment" => only_with(event.issue_number(), WebhookIntent::SyncIssue),
        "pull_request" | "pull_request_review" | "pull_request_review_comment" => {
            only_with(event.pull_request_number(), WebhookIntent::SyncPullRequest)
        }
        "repository" if event.action.as_deref() == Some("deleted") => {
            WebhookIntent::RemoveRepository
        }
        "repository" => WebhookIntent::UpdateRepository,
        "installation" | "installation_repositories" => WebhookIntent::ReconcileInstallation,
        _ => WebhookIntent::Ignore,
    }
}
