use std::collections::BTreeSet;

use async_trait::async_trait;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{AuthError, Authenticator};

/// Knows one token per kind of caller.
pub struct Tokens;

#[async_trait]
impl Authenticator for Tokens {
    async fn verify(
        &self,
        token: &str,
        force_introspection: bool,
    ) -> Result<CallerIdentity, AuthError> {
        let entitled = |entitlement: &str| CallerIdentity {
            subject: format!("{token}-1"),
            entitlements: [entitlement.to_owned()].into(),
            ..CallerIdentity::default()
        };
        let user = entitled("mnemosyne");
        match token {
            "user" | "other-user" => Ok(user),
            "admin" => Ok(CallerIdentity { is_admin: true, ..user }),
            "scope-admin" => {
                Ok(CallerIdentity { scopes: ["mnemosyne:admin".to_owned()].into(), ..user })
            }
            "revoked-admin" if !force_introspection => {
                Ok(CallerIdentity { is_admin: true, ..user })
            }
            "agent" => Ok(CallerIdentity {
                entitlements: BTreeSet::new(),
                audiences: ["mnemosyne".to_owned()].into(),
                ..user
            }),
            "read-only" => Ok(CallerIdentity { is_read_only: true, ..user }),
            "cyberdyne-only" => Ok(entitled("mnemosyne:cyberdyne")),
            "unentitled" => Ok(entitled("other")),
            "auth-down" => Err(AuthError::Unavailable("identity provider at 10.0.0.1".to_owned())),
            _ => Err(AuthError::InvalidToken("unknown token".to_owned())),
        }
    }
}
