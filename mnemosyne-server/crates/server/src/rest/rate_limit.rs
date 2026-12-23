//! Request limits per caller and route, counted in fixed windows.

use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::net::SocketAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::http::request::Parts;
use tokio::time::Instant;

use super::error::ApiError;
use crate::config::{RateLimit, RateLimits};

/// Below this many windows, expired ones are not worth removing.
const MIN_WINDOWS_TO_PURGE: usize = 10_000;

/// Which of the configured limits applies to a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Default,
    /// Routes that call a language model.
    Llm,
    Webhook,
    Health,
    /// Registrations of OAuth clients, which are stored.
    Registration,
}

const REGISTRATIONS: RateLimit = RateLimit { requests: 20, window: Duration::from_secs(60) };

struct Window {
    ends: Instant,
    requests: u32,
}

#[derive(Default)]
struct Windows {
    /// Keyed by a hash of caller and path, so that long paths take no memory.
    open: HashMap<u64, Window>,
    purge_at: usize,
}

pub struct RateLimiter {
    limits: RateLimits,
    hasher: RandomState,
    windows: Mutex<Windows>,
}

impl RateLimiter {
    pub fn new(limits: RateLimits) -> Self {
        Self { limits, hasher: RandomState::new(), windows: Mutex::default() }
    }

    /// Count a request, and refuse it when the caller has used up the limit.
    pub fn count(&self, bucket: Bucket, caller: &str, path: &str) -> Result<(), ApiError> {
        self.check(bucket, caller, path, 1)
    }

    /// Refuse the request if one more would exceed the limit, without counting it.
    pub fn check_open(&self, bucket: Bucket, caller: &str, path: &str) -> Result<(), ApiError> {
        self.check(bucket, caller, path, 0)
    }

    /// Whether to record that a credential from this address was refused.
    ///
    /// Anyone can cause such records, so their number is limited, whatever was requested.
    pub fn may_record_refusal(&self, address: &str) -> bool {
        self.count(Bucket::Default, address, "refused credentials").is_ok()
    }

    fn check(
        &self,
        bucket: Bucket,
        caller: &str,
        path: &str,
        requests: u32,
    ) -> Result<(), ApiError> {
        if !self.limits.enabled {
            return Ok(());
        }
        let limit = self.limit(bucket);
        let now = Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        windows.purge(now);
        let window = windows
            .open
            .entry(self.hasher.hash_one((caller, path)))
            .and_modify(|window| window.restart_if_over(now, limit))
            .or_insert_with(|| Window { ends: now + limit.window, requests: 0 });
        if window.requests >= limit.requests {
            return Err(ApiError::rate_limited(limit, (window.ends - now).as_secs() + 1));
        }
        window.requests += requests;
        Ok(())
    }

    fn limit(&self, bucket: Bucket) -> RateLimit {
        match bucket {
            Bucket::Default => self.limits.default,
            Bucket::Llm => self.limits.llm,
            Bucket::Webhook => self.limits.webhook,
            Bucket::Health => self.limits.health,
            Bucket::Registration => REGISTRATIONS,
        }
    }

    /// The address of the client.
    ///
    /// Each trusted proxy appends the address it saw to `X-Forwarded-For`, so with N proxies
    /// the client is the Nth entry from the right. Entries left of it can be forged.
    pub fn client_address(&self, request: &Parts) -> String {
        let hops = self.limits.trusted_proxy_hops;
        let forwarded = request.headers.get_all("x-forwarded-for");
        let entries: Vec<&str> = forwarded
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .collect();
        match entries.get(entries.len().saturating_sub(hops)) {
            Some(client) if hops > 0 => (*client).to_owned(),
            _ => peer_address(request),
        }
    }
}

fn peer_address(request: &Parts) -> String {
    let peer = request.extensions.get::<ConnectInfo<SocketAddr>>();
    peer.map_or_else(|| "unknown".to_owned(), |peer| peer.0.ip().to_string())
}

impl Window {
    fn restart_if_over(&mut self, now: Instant, limit: RateLimit) {
        if self.ends <= now {
            *self = Self { ends: now + limit.window, requests: 0 };
        }
    }
}

impl Windows {
    /// Remove expired windows whenever their number has doubled.
    fn purge(&mut self, now: Instant) {
        if self.open.len() < self.purge_at.max(MIN_WINDOWS_TO_PURGE) {
            return;
        }
        self.open.retain(|_, window| window.ends > now);
        self.purge_at = self.open.len() * 2;
        self.open.shrink_to(self.purge_at);
    }
}

impl fmt::Display for RateLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let period = match self.window.as_secs() {
            1 => "second",
            60 => "minute",
            3600 => "hour",
            _ => "day",
        };
        write!(f, "{} per 1 {period}", self.requests)
    }
}
