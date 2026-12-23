//! Requests to the GitHub REST API: rate limits, retries and pagination.

use std::time::Duration;

use bytes::Bytes;
use mnemosyne_core::domain::entities::now;
use mnemosyne_core::ports::{GitHubError, GitHubResult};
use reqwest::header::{ACCEPT, HeaderMap, LINK, RETRY_AFTER};
use reqwest::{Response, StatusCode};

use super::{ACCEPT_JSON, API_VERSION};
use crate::url_guard::is_same_origin;

const MAX_PAGES: usize = 100;
const MAX_RATE_LIMIT_WAITS: u32 = 3;
const MAX_SERVER_ERROR_RETRIES: u32 = 2;

/// GitHub answered with a status that has no meaning of its own here.
#[derive(Debug, thiserror::Error)]
#[error("GitHub answered {0}")]
struct UnexpectedStatus(StatusCode);

/// Whether GitHub refused a request, as opposed to being unreachable or rate limited.
pub fn is_refused(error: &GitHubError) -> bool {
    match error {
        GitHubError::Unauthorized(_) | GitHubError::NotFound(_) => true,
        GitHubError::Other(error) => error.is::<UnexpectedStatus>(),
        GitHubError::RateLimited(_) | GitHubError::App(_) => false,
    }
}

pub struct Transport {
    http: reqwest::Client,
    api_url: String,
    max_wait: Duration,
}

impl Transport {
    pub fn new(http: reqwest::Client, api_url: &str, max_wait: Duration) -> Self {
        Self { http, api_url: api_url.trim_end_matches('/').to_owned(), max_wait }
    }

    pub async fn get(&self, token: &str, path: &str) -> GitHubResult<Bytes> {
        let response = self.request(token, &format!("{}{path}", self.api_url)).await?;
        body(response).await
    }

    /// Every page of a listing, undecoded. `path` must have a query.
    pub async fn get_pages(&self, token: &str, path: &str) -> GitHubResult<Vec<Bytes>> {
        let mut next = Some(format!("{}{path}&per_page=100", self.api_url));
        let mut pages = Vec::new();
        while let Some(url) = next.take()
            && pages.len() < MAX_PAGES
        {
            let response = self.request(token, &url).await?;
            next = next_link(response.headers()).filter(|link| self.may_follow(link));
            pages.push(body(response).await?);
        }
        Ok(pages)
    }

    /// A link to another host would receive the token.
    fn may_follow(&self, link: &str) -> bool {
        let is_allowed = is_same_origin(link, &self.api_url);
        if !is_allowed {
            tracing::warn!("refusing to follow a pagination link to another host");
        }
        is_allowed
    }

    async fn request(&self, token: &str, url: &str) -> GitHubResult<Response> {
        let (mut waits, mut retries) = (0, 0);
        loop {
            let response = self.send(token, url).await?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            if status.is_server_error() && retries < MAX_SERVER_ERROR_RETRIES {
                retries += 1;
                tokio::time::sleep(Duration::from_secs(retries.into())).await;
                continue;
            }
            let Some(delay) = rate_limit_delay(response).await else {
                return Err(refusal(status, url));
            };
            if delay > self.max_wait || waits == MAX_RATE_LIMIT_WAITS {
                let seconds = delay.as_secs();
                let message = format!("rate limited by GitHub; resets in about {seconds} seconds");
                return Err(GitHubError::RateLimited(message));
            }
            waits += 1;
            tokio::time::sleep(delay).await;
        }
    }

    async fn send(&self, token: &str, url: &str) -> GitHubResult<Response> {
        let request = self
            .http
            .get(url)
            .bearer_auth(token)
            .header(ACCEPT, ACCEPT_JSON)
            .header("X-GitHub-Api-Version", API_VERSION);
        request.send().await.map_err(unreachable)
    }
}

async fn body(response: Response) -> GitHubResult<Bytes> {
    response.bytes().await.map_err(unreachable)
}

fn unreachable(error: reqwest::Error) -> GitHubError {
    GitHubError::Other(anyhow::Error::new(error).context("GitHub cannot be reached"))
}

fn refusal(status: StatusCode, url: &str) -> GitHubError {
    match status {
        StatusCode::UNAUTHORIZED => {
            GitHubError::Unauthorized("GitHub rejected the credential".to_owned())
        }
        StatusCode::NOT_FOUND => GitHubError::NotFound(url.to_owned()),
        _ => GitHubError::Other(UnexpectedStatus(status).into()),
    }
}

/// How long to wait, or `None` if the response is not about the rate limit.
async fn rate_limit_delay(response: Response) -> Option<Duration> {
    if !matches!(response.status(), StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS) {
        return None;
    }
    let header = |name: &str| Some(response.headers().get(name)?.to_str().ok()?.to_owned());
    let retry_after = header(RETRY_AFTER.as_str());
    let is_used_up = header("x-ratelimit-remaining").as_deref() == Some("0");
    let reset = header("x-ratelimit-reset").and_then(|text| text.parse::<i64>().ok());

    let is_announced = retry_after.is_some() || is_used_up;
    if !is_announced && !mentions_rate_limit(response).await {
        return None;
    }
    let seconds = retry_after
        .and_then(|text| text.parse().ok())
        .unwrap_or_else(|| reset.unwrap_or(0) - now().timestamp() + 1);
    Some(Duration::from_secs(seconds.max(1).unsigned_abs()))
}

async fn mentions_rate_limit(response: Response) -> bool {
    response.text().await.is_ok_and(|text| text.to_lowercase().contains("rate limit"))
}

/// The `rel="next"` target of a `Link` header.
fn next_link(headers: &HeaderMap) -> Option<String> {
    let links = headers.get(LINK)?.to_str().ok()?;
    links.split('<').find_map(|entry| {
        let (url, parameters) = entry.split_once('>')?;
        let mut parameters = parameters.split([';', ',']).map(str::trim);
        parameters.any(|p| p == "rel=\"next\"" || p == "rel=next").then(|| url.to_owned())
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_next_page_is_found_among_other_links() {
        let next = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(LINK, value.parse().unwrap());
            next_link(&headers)
        };
        let links = r#"<https://a/x?page=1>; rel="prev", <https://a/x?ids=1,2&page=3>; rel="next", <https://a/x?page=9>; rel="last""#;
        assert_eq!(next(links).as_deref(), Some("https://a/x?ids=1,2&page=3"));
        assert_eq!(next(r#"<https://a/x?page=1>; rel="prev""#), None);
        assert_eq!(next("garbage"), None);
        assert_eq!(next_link(&HeaderMap::new()), None);
    }
}
