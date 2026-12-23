//! What access tokens and introspection answers say about a caller.

use std::collections::BTreeSet;

use mnemosyne_core::domain::identity::CallerIdentity;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Fields with an unexpected type count as missing, except for `aud` (see `accepts_audience`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Claims {
    #[serde(deserialize_with = "text")]
    sub: Option<String>,
    #[serde(deserialize_with = "text")]
    username: Option<String>,
    #[serde(deserialize_with = "text")]
    email: Option<String>,
    #[serde(deserialize_with = "text")]
    client_id: Option<String>,
    #[serde(deserialize_with = "text")]
    scope: Option<String>,
    /// `Some(null)` when the claim is present but null.
    #[serde(deserialize_with = "present")]
    entitlements: Option<Value>,
    aud: Value,
    is_admin: Value,
    orgs: Value,
}

impl Claims {
    /// Whether the token has the claim, even if it grants nothing.
    pub fn states_entitlements(&self) -> bool {
        self.entitlements.is_some()
    }

    /// User tokens may have no audience, but an audience that is present must include ours.
    pub fn accepts_audience(&self, ours: &str) -> bool {
        let is_absent = match &self.aud {
            Value::Null => true,
            Value::String(audience) => audience.is_empty(),
            Value::Array(audiences) => audiences.is_empty(),
            _ => false,
        };
        is_absent || self.audiences().contains(ours)
    }

    fn audiences(&self) -> BTreeSet<String> {
        match &self.aud {
            Value::String(audience) => [audience.clone()].into(),
            audiences => strings(audiences).collect(),
        }
    }

    fn entitlements(&self) -> BTreeSet<String> {
        match &self.entitlements {
            Some(Value::String(list)) => words(list),
            Some(list) => strings(list).collect(),
            None => BTreeSet::new(),
        }
    }

    /// GitHub logins of the caller's organizations. An organization without a login grants
    /// nothing.
    fn organization_logins(&self) -> Option<BTreeSet<String>> {
        if self.orgs.is_null() {
            return None;
        }
        let organizations = self.orgs.as_array().into_iter().flatten();
        let logins = organizations.filter_map(|organization| organization["github_login"].as_str());
        Some(logins.filter(|login| !login.is_empty()).map(str::to_lowercase).collect())
    }

    pub fn into_identity(self) -> CallerIdentity {
        CallerIdentity {
            entitlements: self.entitlements(),
            audiences: self.audiences(),
            authorized_org_logins: self.organization_logins(),
            scopes: self.scope.as_deref().map(words).unwrap_or_default(),
            subject: self.sub.unwrap_or_default(),
            username: self.username.filter(|name| !name.is_empty()).or(self.email),
            client_id: self.client_id,
            is_admin: self.is_admin == Value::Bool(true),
            is_read_only: false,
        }
    }
}

fn words(text: &str) -> BTreeSet<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn strings(list: &Value) -> impl Iterator<Item = String> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned)
}

fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(Value::deserialize(deserializer)?.as_str().map(str::to_owned))
}

fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    fn identity(claims: Value) -> CallerIdentity {
        serde_json::from_value::<Claims>(claims).unwrap().into_identity()
    }

    #[test]
    fn organizations_come_from_the_orgs_claim() {
        let logins = |orgs: Value| identity(json!({"orgs": orgs})).authorized_org_logins;
        assert_eq!(identity(json!({"sub": "u"})).authorized_org_logins, None);
        assert_eq!(logins(json!([])), Some(BTreeSet::new()));
        assert_eq!(logins(json!("malformed")), Some(BTreeSet::new()));
        assert_eq!(logins(json!([{"id": "1", "github_login": null}])), Some(BTreeSet::new()));
        assert_eq!(
            logins(json!([{"github_login": "AcmeCorp"}, {"github_login": null}, {"id": "3"}])),
            Some(["acmecorp".to_owned()].into())
        );
    }

    #[test]
    fn unexpected_types_grant_nothing() {
        let caller = identity(json!({
            "sub": "u", "is_admin": "false", "scope": 5, "entitlements": {"mnemosyne": true}
        }));
        assert_eq!(caller, CallerIdentity { subject: "u".to_owned(), ..Default::default() });
    }

    #[test]
    fn lists_may_be_written_as_text() {
        let caller = identity(json!({
            "scope": "openid mnemosyne:admin", "entitlements": "a b", "aud": "mnemosyne",
            "username": "", "email": "satoshi@example.com"
        }));
        assert_eq!(caller.scopes.len(), 2);
        assert_eq!(caller.entitlements.len(), 2);
        assert!(caller.audiences.contains("mnemosyne"));
        assert_eq!(caller.username.as_deref(), Some("satoshi@example.com"));
    }

    #[test]
    fn a_present_audience_must_be_ours() {
        let accepts = |aud: Value| {
            serde_json::from_value::<Claims>(json!({"aud": aud})).unwrap().accepts_audience("ours")
        };
        for aud in [json!(null), json!(""), json!([]), json!("ours"), json!(["other", "ours"])] {
            assert!(accepts(aud.clone()), "{aud}");
        }
        for aud in [json!("other"), json!(["other"]), json!(12345), json!([1]), json!({"a": 1})] {
            assert!(!accepts(aud.clone()), "{aud}");
        }
    }
}
