//! Language and importance of files in a repository tree.

use super::text::{basename, glob_match};

const IMPORTANT: [(&str, &str); 26] = [
    ("package.json", "dependency_manifest"),
    ("pyproject.toml", "dependency_manifest"),
    ("requirements*.txt", "dependency_manifest"),
    ("Cargo.toml", "dependency_manifest"),
    ("go.mod", "dependency_manifest"),
    ("pom.xml", "dependency_manifest"),
    ("build.gradle", "dependency_manifest"),
    ("build.gradle.kts", "dependency_manifest"),
    ("composer.json", "dependency_manifest"),
    ("Gemfile", "dependency_manifest"),
    ("uv.lock", "lockfile"),
    ("package-lock.json", "lockfile"),
    ("Dockerfile*", "container"),
    ("docker-compose*.yml", "container"),
    ("docker-compose*.yaml", "container"),
    ("compose*.yaml", "container"),
    (".github/workflows/*.yml", "ci_workflow"),
    (".github/workflows/*.yaml", "ci_workflow"),
    ("*.tf", "infrastructure"),
    ("*.tfvars", "infrastructure"),
    ("openapi.json", "api_spec"),
    ("openapi.yaml", "api_spec"),
    ("openapi.yml", "api_spec"),
    ("alembic.ini", "database"),
    ("justfile", "task_runner"),
    ("Makefile", "task_runner"),
];
const KUBERNETES_DIRS: [&str; 3] = ["k8s/", "kubernetes/", "manifests/"];

/// Why a file matters (for example `ci_workflow`), if it does.
pub fn importance(path: &str) -> Option<&'static str> {
    let name = basename(path);
    let known = IMPORTANT
        .iter()
        .find(|(pattern, _)| glob_match(if pattern.contains('/') { path } else { name }, pattern));
    if let Some((_, kind)) = known {
        return Some(kind);
    }
    let lower = path.to_lowercase();
    let is_manifest = KUBERNETES_DIRS.iter().any(|dir| lower.starts_with(dir))
        && (path.ends_with(".yml") || path.ends_with(".yaml"));
    is_manifest.then_some("kubernetes")
}

pub fn extension(path: &str) -> Option<String> {
    basename(path).rsplit_once('.').map(|(_, extension)| extension.to_lowercase())
}

pub fn language(path: &str) -> Option<&'static str> {
    Some(match extension(path)?.as_str() {
        "py" => "Python",
        "ts" | "tsx" => "TypeScript",
        "js" | "jsx" => "JavaScript",
        "svelte" => "Svelte",
        "go" => "Go",
        "rs" => "Rust",
        "cpp" | "cc" | "hpp" => "C++",
        "c" | "h" => "C",
        "java" => "Java",
        "kt" => "Kotlin",
        "rb" => "Ruby",
        "php" => "PHP",
        "sol" => "Solidity",
        "sv" => "SystemVerilog",
        "v" => "Verilog",
        "sql" => "SQL",
        "sh" => "Shell",
        "yml" | "yaml" => "YAML",
        "json" => "JSON",
        "toml" => "TOML",
        "md" => "Markdown",
        _ => return None,
    })
}
