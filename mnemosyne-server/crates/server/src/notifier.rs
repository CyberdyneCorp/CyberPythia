//! Alert delivery to an incoming webhook, such as Slack's.

use std::time::Duration;

use async_trait::async_trait;
use mnemosyne_core::ports::Notifier;
use serde_json::Value;

use crate::url_guard::{UnsafeUrl, check_public_https};

const TIMEOUT: Duration = Duration::from_secs(10);

pub struct WebhookNotifier {
    http: reqwest::Client,
    url: Option<String>,
}

impl WebhookNotifier {
    /// An empty URL turns delivery off.
    pub fn new(http: reqwest::Client, url: &str, allow_localhost: bool) -> Result<Self, UnsafeUrl> {
        if url.is_empty() {
            return Ok(Self { http, url: None });
        }
        check_public_https(url, allow_localhost)?;
        Ok(Self { http, url: Some(url.to_owned()) })
    }

    async fn post(&self, url: &str, payload: &Value) -> anyhow::Result<()> {
        let request = self.http.post(url).timeout(TIMEOUT).json(payload);
        // The URL is a secret: keep it out of the log.
        let status = request.send().await.map_err(reqwest::Error::without_url)?.status();
        anyhow::ensure!(status.is_success(), "the webhook answered {status}");
        Ok(())
    }
}

#[async_trait]
impl Notifier for WebhookNotifier {
    fn is_configured(&self) -> bool {
        self.url.is_some()
    }

    async fn send(&self, payload: &Value) -> bool {
        let Some(url) = &self.url else { return false };
        let result = self.post(url, payload).await;
        if let Err(error) = &result {
            tracing::warn!(%error, "alert delivery failed");
        }
        result.is_ok()
    }
}
