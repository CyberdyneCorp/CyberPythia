use std::collections::BTreeSet;

use chrono::Duration;
use uuid::Uuid;

use super::App;
use crate::domain::api_keys;
use crate::domain::entities::{ApiKey, now};
use crate::domain::org_scope;
use crate::error::{AppError, AppResult};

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
        if !may_grant(&new.allowed_organizations) {
            let message = "allowed_organizations must name organizations that you can access";
            return Err(AppError::InvalidArgument(message.to_owned()));
        }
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

/// Nobody can create a key that sees more than they do.
fn may_grant(organizations: &[String]) -> bool {
    org_scope::is_unrestricted()
        || (!organizations.is_empty() && organizations.iter().all(|o| org_scope::is_allowed(o)))
}
