//! Caller identity resolved from a validated token or API key.

use std::collections::BTreeSet;

use serde::Deserialize;

/// Organizations a caller may see. `None` means every organization.
pub type OrganizationScope = Option<BTreeSet<String>>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CallerIdentity {
    pub subject: String,
    pub username: Option<String>,
    pub client_id: Option<String>,
    pub scopes: BTreeSet<String>,
    pub entitlements: BTreeSet<String>,
    pub audiences: BTreeSet<String>,
    pub is_admin: bool,
    /// API keys may read but never change data.
    pub is_read_only: bool,
    /// GitHub logins (lower case) from the `orgs` claim. `None`: the token has no such claim.
    /// An empty set grants no organization.
    pub authorized_org_logins: Option<BTreeSet<String>>,
}

impl CallerIdentity {
    /// The product key alone, or qualified with a plan (`key:plan`).
    pub fn has_entitlement(&self, product_key: &str) -> bool {
        self.entitlements.iter().any(|e| e == product_key || plan(e, product_key).is_some())
    }

    pub fn can_access(&self, required_entitlement: &str, service_audience: &str) -> bool {
        self.is_admin
            || self.has_entitlement(required_entitlement)
            || self.scopes.contains(required_entitlement)
            || self.audiences.contains(service_audience)
    }

    pub fn can_administer(&self, admin_scope: &str) -> bool {
        self.is_admin || self.scopes.contains(admin_scope)
    }

    /// Organizations this caller may access.
    ///
    /// Administrators see all. A present `orgs` claim is authoritative, even when empty.
    /// Otherwise plan-qualified entitlements (`key:<org>`) restrict the caller, and a bare
    /// entitlement does not.
    pub fn allowed_organizations(&self, product_key: &str) -> OrganizationScope {
        if self.is_admin {
            return None;
        }
        if let Some(logins) = &self.authorized_org_logins {
            return Some(logins.clone());
        }
        if self.entitlements.contains(product_key) {
            return None;
        }
        let plans: BTreeSet<String> = self
            .entitlements
            .iter()
            .filter_map(|e| plan(e, product_key))
            .map(str::to_lowercase)
            .collect();
        (!plans.is_empty()).then_some(plans)
    }
}

fn plan<'a>(entitlement: &'a str, product_key: &str) -> Option<&'a str> {
    entitlement.strip_prefix(product_key)?.strip_prefix(':')
}
