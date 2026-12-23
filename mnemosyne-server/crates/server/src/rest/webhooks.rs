//! Receiver of GitHub webhooks. Deliveries are authenticated by their signature.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use mnemosyne_core::App;
use mnemosyne_core::domain::webhooks::{WebhookEvent, verify_signature};
use serde_json::Value;
use utoipa_axum::routes;

use super::access::public;
use super::error::ApiResult;
use super::rate_limit::Bucket;
use super::{ApiState, Routes};
use crate::body::{self, BodyError};
use crate::config::Settings;

type Answer = (StatusCode, &'static str);

const TOO_LARGE: Answer = (StatusCode::PAYLOAD_TOO_LARGE, "payload too large");
const TOO_SLOW: Answer = (StatusCode::REQUEST_TIMEOUT, "the payload did not arrive in time");

pub fn routes(api: &ApiState) -> Routes {
    public(api, Bucket::Webhook, Routes::new().routes(routes!(github_webhook)))
}

#[utoipa::path(post, path = "/api/v1/webhooks/github", tag = "webhooks",
    responses((status = 200, description = "What was done with the delivery", body = String)))]
async fn github_webhook(
    State(app): State<Arc<App>>,
    State(settings): State<Arc<Settings>>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<Answer> {
    let max_bytes = settings.rest.webhook_max_body_bytes;
    if declared_length(&headers).is_some_and(|length| length > max_bytes) {
        return Ok(TOO_LARGE);
    }
    let body = match body::read(body, max_bytes).await {
        Ok(body) => body,
        Err(BodyError::TooLarge) => return Ok(TOO_LARGE),
        Err(BodyError::TimedOut) => return Ok(TOO_SLOW),
    };
    let payload = if body.is_empty() { Ok(Value::Null) } else { serde_json::from_slice(&body) };
    let Ok(payload) = payload else {
        return Ok((StatusCode::BAD_REQUEST, "invalid JSON"));
    };
    let event = event(&headers, payload);
    let secret = match &event.installation_id {
        Some(installation_id) => app.webhook_secret(installation_id).await?,
        None => None,
    };
    let signature = text(&headers, "x-hub-signature-256");
    if !secret.is_some_and(|secret| verify_signature(&secret, &body, signature)) {
        return Ok((StatusCode::UNAUTHORIZED, "invalid signature"));
    }
    match app.process_webhook(&event).await {
        Ok(outcome) => Ok((StatusCode::OK, outcome)),
        Err(error) => {
            let delivery = event.delivery_id;
            tracing::error!(?error, delivery, "webhook processing failed");
            Ok((StatusCode::ACCEPTED, "accepted"))
        }
    }
}

fn event(headers: &HeaderMap, payload: Value) -> WebhookEvent {
    let header = |name| text(headers, name).unwrap_or_default().to_owned();
    let installation_id = match &payload["installation"]["id"] {
        Value::Null => None,
        Value::String(id) => Some(id.clone()),
        id => Some(id.to_string()),
    };
    WebhookEvent {
        delivery_id: header("x-github-delivery"),
        event: header("x-github-event"),
        action: payload["action"].as_str().map(str::to_owned),
        installation_id,
        repository_full_name: payload["repository"]["full_name"].as_str().map(str::to_owned),
        payload,
    }
}

fn declared_length(headers: &HeaderMap) -> Option<usize> {
    text(headers, header::CONTENT_LENGTH.as_str())?.parse().ok()
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}
