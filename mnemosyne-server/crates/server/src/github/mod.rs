//! GitHub REST API: repository data and App authentication.

mod app_auth;
mod client;
mod payloads;
mod transport;

pub use app_auth::AppAuthenticator;
pub use client::GitHubClient;

const ACCEPT_JSON: &str = "application/vnd.github+json";
const API_VERSION: &str = "2022-11-28";

/// Percent-encode each segment of a path, so that it cannot change the rest of a URL.
fn encode_path(path: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const RESERVED: &AsciiSet =
        &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~').remove(b'/');
    utf8_percent_encode(path, RESERVED).to_string()
}

#[cfg(test)]
mod tests {
    use super::encode_path;

    #[test]
    fn only_slashes_keep_their_meaning() {
        assert_eq!(encode_path("owner/repo"), "owner/repo");
        assert_eq!(encode_path("dir/a b.py"), "dir/a%20b.py");
        assert_eq!(encode_path("a/b?x=1#y"), "a/b%3Fx%3D1%23y");
        assert_eq!(encode_path("docs/é.md"), "docs/%C3%A9.md");
    }
}
