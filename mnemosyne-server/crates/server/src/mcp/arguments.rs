//! Arguments that several tools share, and lenient parsing of numbers.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Deserializer};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InRepository {
    pub full_name: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InOrganization {
    pub organization: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaybeInOrganization {
    #[serde(default)]
    pub organization: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Numbered {
    pub full_name: String,
    #[serde(deserialize_with = "integer")]
    pub number: i64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InFile {
    pub full_name: String,
    pub path: String,
}

/// A number, or its text: language models mix them up.
pub fn integer<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected an integer")]
    enum Lenient {
        Number(i64),
        Text(String),
    }
    match Lenient::deserialize(deserializer)? {
        Lenient::Number(number) => Ok(number),
        Lenient::Text(text) => {
            text.trim().parse().map_err(|_| serde::de::Error::custom("expected an integer"))
        }
    }
}

/// A limit as a number of items. Negative limits become 0.
pub fn size(limit: i64) -> usize {
    usize::try_from(limit).unwrap_or(0)
}
