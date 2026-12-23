//! The HTTP client shared by every outbound adapter.

use std::time::Duration;

/// Redirects are not followed: a redirect could lead to an internal host.
pub fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("mnemosyne")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
}
