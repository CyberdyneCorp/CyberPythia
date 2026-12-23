//! `owner/name` pair as GitHub renders it.

use serde::{Deserialize, Serialize};

use super::text::static_regex;

// Python's `$` also matches before a final newline; stored names never contain one.
static_regex!(FULL_NAME, r"^[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?/[A-Za-z0-9._-]+$");

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RepositoryFullName(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid repository full name: '{0}'")]
pub struct InvalidFullName(pub String);

impl RepositoryFullName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn owner(&self) -> &str {
        self.0.split_once('/').map_or("", |(owner, _)| owner)
    }

    pub fn name(&self) -> &str {
        self.0.split_once('/').map_or("", |(_, name)| name)
    }
}

impl TryFrom<String> for RepositoryFullName {
    type Error = InvalidFullName;

    fn try_from(value: String) -> Result<Self, InvalidFullName> {
        if FULL_NAME.is_match(&value) { Ok(Self(value)) } else { Err(InvalidFullName(value)) }
    }
}

impl From<RepositoryFullName> for String {
    fn from(name: RepositoryFullName) -> Self {
        name.0
    }
}

impl std::fmt::Display for RepositoryFullName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
