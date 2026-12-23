use mnemosyne_core::domain::enums::PullRequestState;
use mnemosyne_core::testing::{days_ago, issue, pull_request, repository};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Api, USER};

const ROOT: &str = "/api/v1/intelligence";

/// A field each report must have.
const REPOSITORY_REPORTS: [(&str, &str); 13] = [
    ("health", "grade"),
    ("delivery", "has_data"),
    ("backlog", "has_data"),
    ("review-bottlenecks", "has_data"),
    ("maintenance-risk", "level"),
    ("onboarding", "top_findings"),
    ("flow", "wip_issues"),
    ("throughput", "points"),
    ("forecast", "close_rate_per_day"),
    ("work-mix", "distribution"),
    ("quality", "bug_ratio"),
    ("milestones", "milestones"),
    ("team-load", "bus_factor"),
];

const ORGANIZATION_REPORTS: [(&str, &str); 8] = [
    ("intelligence", "organization"),
    ("capabilities", "capabilities"),
    ("openspec-coverage", "with_openspec"),
    ("readiness", "distribution"),
    ("readiness-regressions", "regressions"),
    ("digest", "stale_issues"),
    ("vulnerabilities", "repositories"),
    ("memories", "memories"),
];

#[track_caller]
fn has(report: &Value, field: &str) {
    assert!(report.get(field).is_some(), "no {field} in {report}");
}

#[tokio::test]
async fn every_repository_report_answers_for_indexed_repositories_only() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let mut disabled = repository("cyberdyne/b");
    disabled.enabled = false;
    let disabled = api.add(disabled);
    for (name, field) in REPOSITORY_REPORTS {
        let report = |id: Uuid| format!("{ROOT}/repositories/{id}/{name}");
        has(&api.get(USER, &report(repo.id)).await.ok(200), field);
        api.get(USER, &report(disabled.id)).await.error(404, "not_found");
        api.get(USER, &report(Uuid::new_v4())).await.error(404, "not_found");
    }
}

#[tokio::test]
async fn every_organization_report_answers() {
    let api = Api::new();
    api.add(repository("cyberdyne/a"));
    for (name, field) in ORGANIZATION_REPORTS {
        let report = format!("{ROOT}/organizations/cyberdyne/{name}");
        has(&api.get(USER, &report).await.ok(200), field);
    }
}

#[tokio::test]
async fn reports_across_repositories_can_be_limited_to_an_organization() {
    let api = Api::new();
    let first = api.add(repository("cyberdyne/a"));
    let second = api.add(repository("acme/b"));
    let names = async |path: &str, list: &str| {
        let report = api.get(USER, &format!("{ROOT}/{path}")).await.ok(200);
        let entries = report[list].as_array().unwrap().clone();
        let mut names: Vec<_> =
            entries.iter().map(|entry| entry["full_name"].as_str().unwrap().to_owned()).collect();
        names.sort();
        names
    };
    for (path, list) in [("portfolio", "leaderboard"), ("delivery-scorecard", "scorecard")] {
        assert_eq!(names(path, list).await, ["acme/b", "cyberdyne/a"]);
        assert_eq!(names(&format!("{path}?organization=acme"), list).await, ["acme/b"]);
    }
    let body = json!({ "repository_ids": [first.id, second.id] });
    let compared = api.post(USER, &format!("{ROOT}/compare"), body).await.ok(200);
    assert_eq!(compared["comparison"].as_array().unwrap().len(), 2);
    for ids in [vec![], vec![first.id; 21]] {
        let body = json!({ "repository_ids": ids });
        api.post(USER, &format!("{ROOT}/compare"), body).await.error(422, "validation_error");
    }
}

#[tokio::test]
async fn stale_work_and_recent_activity_are_listed() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let mut old_issue = issue(repo.id, 1);
    old_issue.updated_at = Some(days_ago(40));
    let mut old_pull_request = pull_request(repo.id, 2);
    old_pull_request.state = PullRequestState::Open;
    old_pull_request.updated_at = Some(days_ago(40));
    {
        let mut tables = api.test.store.tables();
        tables.issues.extend([old_issue, issue(repo.id, 3)]);
        tables.pull_requests.push(old_pull_request);
    }
    let count = async |path: &str| {
        let report = api.get(USER, &format!("{ROOT}/{path}")).await.ok(200);
        report["stale"].as_array().unwrap().len()
    };
    assert_eq!(count("stale-issues").await, 1);
    assert_eq!(count("stale-issues?threshold_days=50").await, 0);
    assert_eq!(count("stale-issues?organization=acme").await, 0);
    assert_eq!(count("stale-prs").await, 1);
    let activity = api.get(USER, &format!("{ROOT}/recent-activity?limit=1")).await.ok(200);
    assert!(activity.as_object().unwrap().values().all(|v| v.as_array().unwrap().len() <= 1));
}

#[tokio::test]
async fn everything_is_searched_by_kind() {
    let api = Api::new();
    let repo = api.add(repository("cyberdyne/a"));
    let mut login = issue(repo.id, 1);
    login.title = "Login broken".to_owned();
    api.test.store.tables().issues.push(login);
    let search = format!("{ROOT}/search?query=login");
    let found = api.get(USER, &format!("{search}&kind=issues")).await.ok(200);
    assert_eq!(found["results"][0]["number"], 1);
    assert_eq!(api.get(USER, &search).await.ok(200), json!({ "results": [] }));
    api.get(USER, &format!("{search}&kind=people")).await.error(422, "validation_error");
    api.get(USER, &format!("{ROOT}/search")).await.error(422, "validation_error");
}

#[tokio::test]
async fn organization_memories_are_recorded_and_recalled() {
    let api = Api::new();
    api.add(repository("cyberdyne/a"));
    let memories = format!("{ROOT}/organizations/cyberdyne/memories");
    let body = json!({ "content": "Deploy on Mondays", "kind": "rule" });
    let stored = api.post(USER, &memories, body).await.ok(201);
    assert_eq!(stored["organization"], "cyberdyne");
    let found = api.get(USER, &format!("{memories}?query=mondays")).await.ok(200);
    assert_eq!(found["memories"][0]["kind"], "rule");
}
