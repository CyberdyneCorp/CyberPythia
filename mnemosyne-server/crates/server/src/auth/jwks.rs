//! Local validation of RS256 tokens against the published keys.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use jsonwebtoken::jwk::{Jwk, KeyAlgorithm};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use mnemosyne_core::ports::AuthError;
use serde::Deserialize;
use serde_json::Value;

use super::claims::Claims;
use super::unavailable;
use crate::config::Auth;

const TIMEOUT: Duration = Duration::from_secs(10);

pub struct JwksVerifier {
    http: reqwest::Client,
    url: String,
    audience: String,
    validation: Validation,
    cache_ttl: Duration,
    min_refresh: Duration,
    cache: Mutex<Cache>,
    /// Held while the keys are downloaded.
    download: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Cache {
    keys: HashMap<String, DecodingKey>,
    fetched_at: Option<Instant>,
    /// The last download, whether it worked or not.
    attempted_at: Option<Instant>,
}

#[derive(Deserialize)]
struct KeySet {
    #[serde(default)]
    keys: Vec<Value>,
}

impl Cache {
    /// Whether the last download failed, so that a key may exist without being known here.
    fn is_outdated(&self) -> bool {
        self.fetched_at < self.attempted_at
    }
}

impl JwksVerifier {
    pub fn new(http: reqwest::Client, settings: &Auth) -> Self {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.leeway = 0;
        validation.validate_nbf = true;
        // Checked separately: a missing audience is allowed.
        validation.validate_aud = false;
        validation.set_issuer(&[&settings.token_issuer]);
        validation.set_required_spec_claims(&["exp", "sub", "iss"]);
        Self {
            http,
            url: settings.jwks_url.clone(),
            audience: settings.service_audience.clone(),
            validation,
            cache_ttl: settings.jwks_cache_ttl,
            min_refresh: settings.jwks_min_refresh,
            cache: Mutex::default(),
            download: tokio::sync::Mutex::new(()),
        }
    }

    /// The claims of a valid token. Errors do not tell which check failed.
    pub async fn verify(&self, token: &str) -> Result<Claims, AuthError> {
        let header = decode_header(token).map_err(|_| invalid("malformed token"))?;
        let key_id = header.kid.ok_or_else(|| invalid("token has no kid"))?;
        let key = self.key(&key_id).await?;
        let token = decode::<Claims>(token, &key, &self.validation)
            .map_err(|_| invalid("token validation failed"))?;
        if !token.claims.accepts_audience(&self.audience) {
            return Err(invalid("token validation failed"));
        }
        Ok(token.claims)
    }

    async fn key(&self, id: &str) -> Result<DecodingKey, AuthError> {
        if let Some(key) = self.fresh_key(id) {
            return Ok(key);
        }
        // Wait for a download that is already running: it may bring the key.
        let _download = self.download.lock().await;
        if self.fresh_key(id).is_none() && self.may_download() {
            self.download_keys().await?;
        }
        let cache = self.cache();
        cache.keys.get(id).cloned().ok_or_else(|| {
            if cache.is_outdated() {
                AuthError::Unavailable("JWKS fetch failed recently".to_owned())
            } else {
                invalid("unknown signing key")
            }
        })
    }

    fn fresh_key(&self, id: &str) -> Option<DecodingKey> {
        let cache = self.cache();
        let is_fresh = cache.fetched_at.is_some_and(|at| at.elapsed() <= self.cache_ttl);
        cache.keys.get(id).filter(|_| is_fresh).cloned()
    }

    fn may_download(&self) -> bool {
        self.cache().attempted_at.is_none_or(|at| at.elapsed() >= self.min_refresh)
    }

    async fn download_keys(&self) -> Result<(), AuthError> {
        self.cache().attempted_at = Some(Instant::now());
        let failed = |error| unavailable("JWKS fetch failed", error);
        let request = self.http.get(&self.url).timeout(TIMEOUT);
        let response = request.send().await.and_then(|r| r.error_for_status()).map_err(failed)?;
        let set: KeySet = response.json().await.map_err(failed)?;

        let mut cache = self.cache();
        cache.keys = set.keys.into_iter().filter_map(rs256_key).collect();
        cache.fetched_at = Some(Instant::now());
        Ok(())
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The key with its id, or `None` for other kinds of keys.
fn rs256_key(jwk: Value) -> Option<(String, DecodingKey)> {
    let jwk: Jwk = serde_json::from_value(jwk).ok()?;
    let is_rs256 = jwk.common.key_algorithm.is_none_or(|a| a == KeyAlgorithm::RS256);
    let key = DecodingKey::from_jwk(&jwk).ok().filter(|_| is_rs256)?;
    Some((jwk.common.key_id?, key))
}

fn invalid(reason: &str) -> AuthError {
    AuthError::InvalidToken(reason.to_owned())
}
