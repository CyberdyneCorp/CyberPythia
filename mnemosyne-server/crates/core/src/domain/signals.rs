//! Presence of CI, tests and similar signals in a file tree.

use serde::{Deserialize, Serialize};

use super::enums::IndexingMode;
use super::text::{basename, static_regex};

static_regex!(TEST_FILE, r"(^|/)(test_[^/]+|[^/]+_test|[^/]+\.(spec|test))\.[^/]+$");
static_regex!(TEST_DIR, r"(^|/)(tests?|__tests__)/");

const CI_FILES: [&str; 4] =
    [".gitlab-ci.yml", ".circleci/config.yml", "azure-pipelines.yml", "jenkinsfile"];
const MANIFESTS: [&str; 7] = [
    "package.json",
    "pyproject.toml",
    "go.mod",
    "cargo.toml",
    "pom.xml",
    "build.gradle",
    "gemfile",
];
const SCANNERS: [&str; 5] = ["codeql", "semgrep", "trivy", "snyk", "security"];
const WORKFLOWS: &str = ".github/workflows/";

/// `None` means unknown: the indexing mode captures no file tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositorySignals {
    pub has_ci: Option<bool>,
    pub has_tests: Option<bool>,
    pub has_dependency_manifest: Option<bool>,
    pub has_contributing: Option<bool>,
    pub has_license: Option<bool>,
    pub has_dependabot: Option<bool>,
    pub has_security_scanning: Option<bool>,
}

pub fn detect<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    mode: IndexingMode,
) -> RepositorySignals {
    if !mode.includes_file_tree() {
        return RepositorySignals::default();
    }
    let paths: Vec<String> = paths.into_iter().map(str::to_lowercase).collect();
    let any = |test: fn(&str) -> bool| Some(paths.iter().any(|path| test(path)));
    RepositorySignals {
        has_ci: any(is_ci),
        has_tests: any(|p| TEST_DIR.is_match(p) || TEST_FILE.is_match(p)),
        has_dependency_manifest: any(is_manifest),
        has_contributing: any(|p| basename(p).starts_with("contributing")),
        has_license: any(|p| basename(p).starts_with("license")),
        has_dependabot: any(|p| matches!(p, ".github/dependabot.yml" | ".github/dependabot.yaml")),
        has_security_scanning: any(|p| {
            p.starts_with(WORKFLOWS) && SCANNERS.iter().any(|scanner| p.contains(scanner))
        }),
    }
}

fn is_ci(path: &str) -> bool {
    let is_workflow =
        path.starts_with(WORKFLOWS) && (path.ends_with(".yml") || path.ends_with(".yaml"));
    is_workflow || CI_FILES.contains(&path)
}

fn is_manifest(path: &str) -> bool {
    MANIFESTS.contains(&path) || (path.starts_with("requirements") && path.ends_with(".txt"))
}
