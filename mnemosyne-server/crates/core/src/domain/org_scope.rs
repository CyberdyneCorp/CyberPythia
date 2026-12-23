//! Organization boundary of the current request or job.
//!
//! Every repository read consults it. Without an established scope, access to every
//! organization is denied, so an entry point that forgets to set one cannot leak data.

use std::future::Future;

use super::identity::OrganizationScope;

tokio::task_local! {
    static SCOPE: OrganizationScope;
}

/// Run `work` with access limited to `scope` (`None` = every organization).
///
/// The scope is not inherited by tasks spawned inside `work`; they are denied by default.
pub async fn with_scope<F: Future>(scope: OrganizationScope, work: F) -> F::Output {
    SCOPE.scope(scope, work).await
}

/// Run a background job or webhook, which legitimately spans all organizations.
pub async fn unrestricted<F: Future>(work: F) -> F::Output {
    with_scope(None, work).await
}

/// Whether every organization is accessible. False when no scope is set.
pub fn is_unrestricted() -> bool {
    SCOPE.try_with(Option::is_none).unwrap_or(false)
}

/// Whether repositories of `owner` are accessible. False when no scope is set.
pub fn is_allowed(owner: &str) -> bool {
    SCOPE
        .try_with(|scope| match scope {
            None => true,
            Some(logins) => logins.contains(&owner.to_lowercase()),
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(login: &str) -> OrganizationScope {
        Some([login.to_owned()].into())
    }

    #[tokio::test]
    async fn denies_everything_without_a_scope() {
        assert!(!is_allowed("acme"));
        assert!(!is_unrestricted());
    }

    #[tokio::test]
    async fn restricts_to_the_given_organizations_ignoring_case() {
        with_scope(only("acme"), async {
            assert!(is_allowed("Acme"));
            assert!(!is_allowed("other"));
            assert!(!is_unrestricted());
        })
        .await;
        assert!(!is_allowed("acme"), "the scope ends with the request");
    }

    #[tokio::test]
    async fn empty_scope_denies_everything() {
        with_scope(Some([].into()), async { assert!(!is_allowed("acme")) }).await;
    }

    #[tokio::test]
    async fn spawned_tasks_do_not_inherit_the_scope() {
        let allowed =
            unrestricted(async { tokio::spawn(async { is_allowed("acme") }).await }).await;
        assert!(!allowed.unwrap());
    }

    #[tokio::test]
    async fn unrestricted_allows_every_organization() {
        unrestricted(async { assert!(is_unrestricted() && is_allowed("any")) }).await;
    }
}
