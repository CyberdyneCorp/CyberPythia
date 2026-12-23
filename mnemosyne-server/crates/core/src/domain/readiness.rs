//! Readiness gate of a project: MVP, READY or DONE, from signals visible on GitHub.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Open bugs must stay below this share of open issues for DONE.
const MAX_BUG_RATIO: f64 = 0.25;

/// `None` means the signal is unknown, which never counts as met.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReadinessInputs {
    pub has_readme: Option<bool>,
    pub has_guide_doc: Option<bool>,
    pub has_adr: Option<bool>,
    pub has_security_doc: Option<bool>,
    pub has_openspec: Option<bool>,
    pub has_ci: Option<bool>,
    pub has_tests: Option<bool>,
    pub has_dependency_manifest: Option<bool>,
    pub has_dependabot: Option<bool>,
    pub has_security_scanning: Option<bool>,
    pub has_releases: Option<bool>,
    pub open_critical_vulns: Option<i64>,
    pub closed_issues: i64,
    pub merged_prs: i64,
    pub open_issues: i64,
    pub open_bugs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Readiness {
    pub gate: &'static str,
    pub ready_checks: IndexMap<&'static str, &'static str>,
    pub done_checks: IndexMap<&'static str, &'static str>,
    pub missing_for_ready: Vec<&'static str>,
    pub missing_for_done: Vec<&'static str>,
}

type Check = (&'static str, Option<bool>);

pub fn classify(inputs: &ReadinessInputs) -> Readiness {
    let ready: [Check; 7] = [
        ("ci", inputs.has_ci),
        ("tests", inputs.has_tests),
        ("documented_design", either(inputs.has_openspec, inputs.has_adr)),
        ("closed_issues", Some(inputs.closed_issues > 0)),
        ("merged_prs", Some(inputs.merged_prs > 0)),
        ("readme", inputs.has_readme),
        ("guide_docs", inputs.has_guide_doc),
    ];
    let done: [Check; 6] = [
        ("dependency_manifest", inputs.has_dependency_manifest),
        ("monitoring", either(inputs.has_dependabot, inputs.has_security_scanning)),
        ("security_doc", inputs.has_security_doc),
        ("low_bug_ratio", Some(has_low_bug_ratio(inputs))),
        ("releases", inputs.has_releases),
        ("no_critical_vulns", inputs.open_critical_vulns.map(|count| count == 0)),
    ];
    let missing_for_ready = missing(&ready);
    let missing_for_done = [missing_for_ready.clone(), missing(&done)].concat();
    Readiness {
        gate: match (missing_for_ready.is_empty(), missing_for_done.is_empty()) {
            (_, true) => "DONE",
            (true, false) => "READY",
            (false, false) => "MVP",
        },
        ready_checks: statuses(&ready),
        done_checks: statuses(&done),
        missing_for_ready,
        missing_for_done,
    }
}

/// Met when one signal is present; unknown only when both are unknown.
fn either(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    if a.is_none() && b.is_none() { None } else { Some(a == Some(true) || b == Some(true)) }
}

fn has_low_bug_ratio(inputs: &ReadinessInputs) -> bool {
    inputs.open_issues == 0 || (inputs.open_bugs as f64 / inputs.open_issues as f64) < MAX_BUG_RATIO
}

fn missing(checks: &[Check]) -> Vec<&'static str> {
    checks.iter().filter(|(_, met)| *met != Some(true)).map(|(name, _)| *name).collect()
}

fn statuses(checks: &[Check]) -> IndexMap<&'static str, &'static str> {
    let status = |met| match met {
        None => "unknown",
        Some(true) => "met",
        Some(false) => "missing",
    };
    checks.iter().map(|(name, met)| (*name, status(*met))).collect()
}
