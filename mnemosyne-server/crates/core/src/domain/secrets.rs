//! Secret scanning before content is stored or embedded.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::text::{split_lines, static_regex};

const ENTROPY_THRESHOLD: f64 = 4.5;

static_regex!(ENTROPY_CANDIDATE, r#"['"]([A-Za-z0-9+/=_-]{32,})['"]"#);

static RULES: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("github_token", r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,}\b"),
        ("github_fine_grained_pat", r"\bgithub_pat_[A-Za-z0-9_]{60,}\b"),
        ("aws_access_key", r"\bAKIA[0-9A-Z]{16}\b"),
        ("private_key_block", r"-----BEGIN (?:RSA |EC |OPENSSH |PGP )?PRIVATE KEY-----"),
        ("slack_token", r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b"),
        ("openai_key", r"\bsk-[A-Za-z0-9_-]{20,}\b"),
        ("jwt", r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b"),
        (
            "generic_assignment",
            r#"(?i)\b(?:api[_-]?key|secret|password|token)\b\s*[:=]\s*['"][^'"\s]{16,}['"]"#,
        ),
    ]
    .into_iter()
    .map(|(rule, source)| (rule, Regex::new(source).expect("valid pattern")))
    .collect()
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretFinding {
    pub rule: String,
    pub line_number: usize,
}

/// At most one finding per line, numbered from 1.
pub fn scan(content: &str) -> Vec<SecretFinding> {
    split_lines(content)
        .into_iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let rule = matching_rule(line)?.to_owned();
            Some(SecretFinding { rule, line_number: index + 1 })
        })
        .collect()
}

pub fn has_secrets(content: &str) -> bool {
    split_lines(content).into_iter().any(|line| matching_rule(line).is_some())
}

fn matching_rule(line: &str) -> Option<&'static str> {
    if let Some((rule, _)) = RULES.iter().find(|(_, pattern)| pattern.is_match(line)) {
        return Some(rule);
    }
    ENTROPY_CANDIDATE
        .captures_iter(line)
        .any(|found| entropy(&found[1]) >= ENTROPY_THRESHOLD)
        .then_some("high_entropy")
}

/// Shannon entropy in bits per character.
fn entropy(value: &str) -> f64 {
    let mut counts: HashMap<char, usize> = HashMap::new();
    for c in value.chars() {
        *counts.entry(c).or_default() += 1;
    }
    let length = value.chars().count() as f64;
    -counts.values().map(|&n| n as f64 / length).map(|p| p * p.log2()).sum::<f64>()
}
