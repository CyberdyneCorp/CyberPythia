//! Replays the inputs recorded from the Python release and compares every output.
//!
//! Fixtures come from `parity/export_fixtures.py`.

#![allow(clippy::unwrap_used)] // Helpers outside #[test] functions are not exempt.

use std::collections::HashMap;

use mnemosyne_core::domain::entities::{Issue, PullRequest, Timestamp};
use mnemosyne_core::domain::enums::IndexingMode;
use mnemosyne_core::domain::full_name::RepositoryFullName;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::domain::metrics::Counts;
use mnemosyne_core::domain::path_policy::PathPolicy;
use mnemosyne_core::domain::webhooks::WebhookEvent;
use mnemosyne_core::domain::{
    api_keys, chunker, delivery, documents, embedding, files, health, metrics, openspec, readiness,
    relevance, secrets, signals, signed_state, webhooks,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn cases(name: &str) -> Vec<Value> {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let cases: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert!(!cases.is_empty(), "{name} has no cases");
    cases
}

fn read<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap()
}

/// Compare as JSON. Floats may differ by rounding in the last digits only.
fn assert_same(actual: impl Serialize, expected: &Value, context: &Value) {
    let actual = serde_json::to_value(actual).unwrap();
    assert!(same(&actual, expected), "\nrust:   {actual}\npython: {expected}\ncase:   {context}");
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            x == y || (x - y).abs() <= 1e-12 * x.abs().max(y.abs())
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn strings(value: &Value) -> Vec<&str> {
    value.as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect()
}

#[test]
fn code_chunks() {
    for case in cases("chunker") {
        let size = |key: &str| usize::try_from(case[key].as_u64().unwrap()).unwrap();
        let chunker = chunker::CodeChunker {
            window_lines: size("window"),
            overlap: size("overlap"),
            max_chunk_lines: size("max"),
        };
        let chunks = chunker.chunk(case["content"].as_str().unwrap(), case["language"].as_str());
        assert_same(chunks, &case["chunks"], &case["content"]);
    }
}

#[test]
fn paths() {
    for case in cases("paths") {
        let path = case["path"].as_str().unwrap();
        let actual = json!({
            "path": path,
            "is_documentation": documents::is_documentation_path(path),
            "document_type": documents::classify(path),
            "importance": files::importance(path),
            "language": files::language(path),
            "extension": files::extension(path),
        });
        assert_same(actual, &case, &case);
    }
}

#[test]
fn path_policy() {
    for case in cases("path_policy") {
        let policy = PathPolicy::from_ignore_file(case["ignore_file"].as_str());
        let ignored: Vec<&str> =
            strings(&case["paths"]).into_iter().filter(|p| policy.is_ignored(p)).collect();
        assert_same(ignored, &case["ignored"], &case["ignore_file"]);
    }
}

#[test]
fn repository_signals() {
    for case in cases("signals") {
        let mode: IndexingMode = read(&case["mode"]);
        assert_same(signals::detect(strings(&case["paths"]), mode), &case["signals"], &case);
    }
}

#[test]
fn document_titles_and_chunks() {
    for case in cases("titles") {
        let title = documents::title("a/b.md", case["content"].as_str().unwrap());
        assert_same(title, &case["title"], &case);
    }
    for case in cases("markdown_chunks") {
        let chunks = documents::chunk_markdown(case["content"].as_str().unwrap());
        assert_same(chunks, &case["chunks"], &case["content"]);
    }
}

#[test]
fn secret_findings() {
    for case in cases("secrets") {
        let content = case["content"].as_str().unwrap();
        let findings = secrets::scan(content);
        assert_eq!(secrets::has_secrets(content), !findings.is_empty());
        assert_same(findings, &case["findings"], &case);
    }
}

#[test]
fn openspec_changes() {
    for case in cases("openspec") {
        let paths = strings(&case["paths"]);
        let contents: HashMap<String, String> = read(&case["contents"]);
        let folders = openspec::find_change_folders(paths.iter().copied());
        assert_same(folders.iter().collect::<Vec<_>>(), &case["folders"], &case);
        for ((folder, id), expected) in folders.iter().zip(case["changes"].as_array().unwrap()) {
            let change = openspec::parse_change(folder, id, paths.iter().copied(), &contents);
            let actual = json!({
                "change_id": change.change_id, "path": change.path, "status": change.status,
                "proposal": change.proposal, "design": change.design, "tasks": change.tasks,
                "affected_specs": change.affected_specs, "content_hash": change.content_hash(),
            });
            assert_same(actual, expected, expected);
        }
    }
}

#[test]
fn keyword_relevance() {
    for case in cases("relevance") {
        let query = case["query"].as_str().unwrap();
        let weights: Vec<f64> =
            read::<Option<Vec<f64>>>(&case["weights"]).unwrap_or_else(|| vec![1.0, 1.0]);
        let fields: Vec<Option<String>> = read(&case["fields"]);
        let fields: Vec<_> = fields.iter().map(Option::as_deref).zip(weights).collect();
        assert_same(relevance::tokenize(query), &case["tokens"], &case);
        assert_same(relevance::keyword_score(query, &fields), &case["score"], &case);
    }
}

#[test]
fn repository_names() {
    for case in cases("full_names") {
        let value = case["value"].as_str().unwrap();
        // Python's `$` accepts one trailing newline. GitHub never sends one, so Rust refuses it.
        let expected = case["valid"].as_bool().unwrap() && !value.ends_with('\n');
        assert_eq!(RepositoryFullName::try_from(value.to_owned()).is_ok(), expected, "{value:?}");
    }
}

#[test]
fn fallback_embedding() {
    for case in cases("hash_embedding") {
        let dimensions = usize::try_from(case["dimensions"].as_u64().unwrap()).unwrap();
        let vector = embedding::hash_embedding(case["text"].as_str().unwrap(), dimensions);
        assert_same(vector, &case["vector"], &case);
    }
}

#[test]
fn issue_and_pull_request_metrics() {
    for case in cases("issue_metrics") {
        let (issues, now): (Vec<Issue>, Timestamp) = (read(&case["issues"]), read(&case["now"]));
        let actual = metrics::issue_metrics(&issues, now, metrics::DEFAULT_STALE_DAYS);
        assert_same(actual, &case["metrics"], &Value::Null);
    }
    for case in cases("pr_metrics") {
        let prs: Vec<PullRequest> = read(&case["pull_requests"]);
        let actual =
            metrics::pull_request_metrics(&prs, read(&case["now"]), metrics::DEFAULT_STALE_DAYS);
        assert_same(actual, &case["metrics"], &Value::Null);
    }
}

#[test]
fn health_and_readiness() {
    for case in cases("health") {
        let actual = health::score(&read(&case["inputs"]), read(&case["now"]));
        assert_same(actual, &case["health"], &case["inputs"]);
    }
    for case in cases("readiness") {
        assert_same(readiness::classify(&read(&case["inputs"])), &case["result"], &case["inputs"]);
    }
}

#[test]
fn delivery_statistics() {
    for case in cases("percentiles") {
        let values: Vec<f64> = read(&case["values"]);
        assert_same(delivery::percentiles(&values), &case["percentiles"], &case);
        let ages: Vec<f64> = values.iter().map(|days| days * 86_400.0).collect();
        assert_same(delivery::aging_buckets(&ages), &case["aging"], &case);
    }
    for case in cases("work_mix") {
        let labels: Vec<Vec<String>> = read(&case["labels"]);
        assert_same(delivery::work_mix(&labels), &case["mix"], &case);
    }
    for case in cases("author_rules") {
        let counts: Counts = read(&case["counts"]);
        assert_same(delivery::bus_factor(&counts), &case["bus_factor"], &case);
        assert_same(delivery::review_concentration(&counts), &case["concentration"], &case);
    }
    for case in cases("forecast") {
        let deltas: Vec<i64> = read(&case["deltas"]);
        let actual = delivery::backlog_forecast(case["open"].as_i64().unwrap(), &deltas, 2);
        assert_same(actual, &case["forecast"], &case);
    }
}

#[test]
fn keys_and_signatures() {
    let case = &cases("crypto")[0];
    let secret = signed_state::derive_secret(case["key"].as_str().unwrap());
    assert_eq!(case["state_secret"], secret);
    assert_eq!(case["empty_state_secret"], signed_state::derive_secret(""));

    let expires: Timestamp = read(&case["expires_at"]);
    for state in case["states"].as_array().unwrap() {
        let organization = state["organization"].as_str().unwrap();
        let subject = state["subject"].as_str().unwrap();
        let token = state["token"].as_str().unwrap();
        let verified = signed_state::verify(&secret, token, Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(
            (verified.organization.as_str(), verified.subject.as_str()),
            (organization, subject)
        );
        assert_eq!(signed_state::sign(&secret, organization, subject, expires), token);
    }
    for key in case["api_keys"].as_array().unwrap() {
        let plaintext = key["key"].as_str().unwrap();
        assert_eq!(key["hash"], api_keys::hash(plaintext));
        assert_eq!(key["prefix"], api_keys::display_prefix(plaintext));
    }
    let hook = &case["webhook"];
    let (secret, body) = (hook["secret"].as_str().unwrap(), hook["body"].as_str().unwrap());
    assert_eq!(hook["signature"], webhooks::signature(secret, body.as_bytes()));
    assert!(webhooks::verify_signature(secret, body.as_bytes(), hook["signature"].as_str()));
    assert!(!webhooks::verify_signature(secret, b"{}", hook["signature"].as_str()));
    assert!(!webhooks::verify_signature(secret, body.as_bytes(), None));
}

#[test]
fn caller_permissions() {
    for case in cases("identities") {
        let caller: CallerIdentity = read(&case["caller"]);
        let actual = json!({
            "caller": case["caller"],
            "can_access": caller.can_access("mnemosyne", "mnemosyne"),
            "can_administer": caller.can_administer("mnemosyne:admin"),
            "organizations": caller.allowed_organizations("mnemosyne"),
        });
        assert_same(actual, &case, &case);
    }
}

#[test]
fn webhook_routing() {
    for case in cases("webhooks") {
        let event = WebhookEvent {
            delivery_id: "d".into(),
            event: read(&case["event"]),
            action: case["payload"]["action"].as_str().map(str::to_owned),
            installation_id: None,
            repository_full_name: None,
            payload: case["payload"].clone(),
        };
        assert_same(webhooks::route(&event), &case["intent"], &case);
        assert_same(event.issue_number(), &case["issue_number"], &case);
        assert_same(event.pull_request_number(), &case["pull_request_number"], &case);
    }
}
