use std::collections::BTreeSet;

use chrono::Duration;
use uuid::Uuid;

use super::App;
use crate::domain::api_keys;
use crate::domain::entities::{ApiKey, now};
use crate::error::AppResult;

#[derive(Debug, Clone, Default)]
pub struct NewApiKey {
    pub label: String,
    pub created_by: String,
    /// `None` or 0 = the key never expires.
    pub expires_in_days: Option<i64>,
    /// Empty = every organization.
    pub allowed_organizations: Vec<String>,
}

/// A new key with its plaintext, which is shown once.
pub struct CreatedApiKey {
    pub key: ApiKey,
    pub plaintext: String,
}

impl App {
    pub async fn create_api_key(&self, new: NewApiKey) -> AppResult<CreatedApiKey> {
        let created_at = now();
        let plaintext = api_keys::generate();
        let organizations: BTreeSet<String> =
            new.allowed_organizations.iter().map(|login| login.to_lowercase()).collect();
        let key = ApiKey {
            id: Uuid::new_v4(),
            label: new.label,
            prefix: api_keys::display_prefix(&plaintext).to_owned(),
            key_hash: api_keys::hash(&plaintext),
            created_by: new.created_by,
            created_at,
            expires_at: new
                .expires_in_days
                .filter(|days| *days != 0)
                .map(|days| created_at + Duration::days(days)),
            revoked: false,
            allowed_organizations: (!organizations.is_empty())
                .then(|| organizations.into_iter().collect()),
        };
        self.ports.api_keys.save(&key).await?;
        Ok(CreatedApiKey { key, plaintext })
    }
}
