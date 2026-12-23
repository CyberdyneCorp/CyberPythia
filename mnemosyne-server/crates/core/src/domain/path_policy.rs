//! Paths excluded from capture: a fixed denylist plus the repository's `.mnemosyneignore`.

use super::text::{glob_match, split_lines, strip};

pub const IGNORE_FILE_NAME: &str = ".mnemosyneignore";

const DEFAULT_DENYLIST: [&str; 17] = [
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "*.crt",
    "*.p12",
    "*.sqlite",
    "*.db",
    "secrets/",
    "credentials/",
    "private/",
    "node_modules/",
    "dist/",
    "build/",
    "target/",
    ".venv/",
    "__pycache__/",
];

#[derive(Debug, Clone)]
pub struct PathPolicy {
    rules: Vec<String>,
}

impl PathPolicy {
    /// The denylist plus the rules of an ignore file; `#` starts a comment.
    pub fn from_ignore_file(content: Option<&str>) -> Self {
        let custom = split_lines(content.unwrap_or_default())
            .into_iter()
            .map(strip)
            .filter(|line| !line.is_empty() && !line.starts_with('#'));
        Self { rules: DEFAULT_DENYLIST.into_iter().chain(custom).map(str::to_owned).collect() }
    }

    pub fn is_ignored(&self, path: &str) -> bool {
        let path = path.trim_start_matches('/');
        self.rules.iter().any(|rule| matches_rule(path, rule))
    }
}

fn matches_rule(path: &str, rule: &str) -> bool {
    let (directories, name) = path.rsplit_once('/').unwrap_or(("", path));
    if rule.ends_with('/') {
        let directory = rule.trim_end_matches('/');
        if directory.contains('/') {
            // Several segments: a prefix from the root.
            return path.strip_prefix(directory).is_some_and(|rest| rest.starts_with('/'));
        }
        // One segment: a directory at any depth.
        return path.contains('/') && directories.split('/').any(|d| glob_match(d, directory));
    }
    if rule.contains('/') {
        return glob_match(path, &rule.replace("**", "*"));
    }
    glob_match(name, rule)
}
