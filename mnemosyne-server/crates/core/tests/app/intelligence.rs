//! Health, portfolio, capabilities, vulnerabilities, cross-repository lists and digests.

use mnemosyne_core::app::SearchKind;
use mnemosyne_core::domain::entities::{Issue, Milestone, PullRequest, Repository};
use mnemosyne_core::domain::enums::{IndexingMode, PullRequestState};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::testing::{TestApp, days_ago, issue, pull_request, repository, source_file};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{add, add_history, assert_refused, pluck, set_metrics};

/// Set typical metrics, with `issues` replacing some of the issue metrics.
fn measure(t: &TestApp, id: Uuid, issues: Value) {
    let mut issue_metrics = json!({
        "open_count": 5, "closed_count": 20, "median_resolution_seconds": 172_800.0,
        "stale_issues": [], "by_label": { "bug": 3, "feature": 2 }, "by_assignee": {},
    });
    let replaced = issues.as_object().unwrap().clone();
    issue_metrics.as_object_mut().unwrap().extend(replaced);
    let pr_metrics = json!({
        "merged_count": 12, "open_count": 3, "median_time_to_merge_seconds": 86_400.0,
        "merge_rate": 0.9, "size_distribution": { "S": 8, "M": 4 },
        "stale_prs": [], "by_reviewer": { "alice": 8, "bob": 2 },
    });
    let summary = json!({
        "has_readme": true, "has_docs": true, "has_openspec": true,
        "documents": 4, "openspec_changes": 1,
    });
    set_metrics(t, id, issue_metrics, pr_metrics, summary);
}

fn stale_items(count: i64, age_days: f64) -> Value {
    let item = |number| json!({ "number": number, "title": "t", "age_days": age_days });
    json!((0..count).map(item).collect::<Vec<_>>())
}

fn with_tree(t: &TestApp, repository: Repository, paths: &[&str]) -> Repository {
    let indexing_mode = IndexingMode::CodeMetadata;
    let repo = add(t, Repository { indexing_mode, ..repository });
    t.store.tables().files.extend(paths.iter().map(|path| source_file(repo.id, path)));
    repo
}

#[tokio::test]
async fn health_uses_the_file_tree() {
    unrestricted(async {
        let t = TestApp::default();
        let paths = [".github/workflows/ci.yml", "tests/test_x.py"];
        let id = with_tree(&t, repository("cyberdyne/skynet"), &paths).id;
        measure(&t, id, json!({}));
        let health = t.app.repository_health(id).await.unwrap();
        assert!(health.has_data && health.grade.is_some());
        let testing = health.components.iter().find(|c| c.name == "testing_ci").unwrap();
        assert_eq!(testing.score, Some(100.0));
    })
    .await;
}

#[tokio::test]
async fn health_requires_an_indexed_repository() {
    unrestricted(async {
        let t = TestApp::default();
        assert_refused!(t.app.repository_health(Uuid::new_v4()).await, UnknownResource);
        let id = add(&t, Repository { enabled: false, ..repository("cyberdyne/a") }).id;
        measure(&t, id, json!({}));
        assert_refused!(t.app.repository_health(id).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn reports_without_metrics_have_no_data() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, Repository { last_synced_at: None, ..repository("cyberdyne/a") }).id;
        let delivery = t.app.delivery_metrics(id).await.unwrap();
        assert_eq!((delivery.has_data, delivery.merge_rate), (false, None));
        assert!(!t.app.backlog_metrics(id).await.unwrap().has_data);
        assert!(!t.app.review_bottlenecks(id).await.unwrap().has_data);
        let risk = t.app.maintenance_risk(id).await.unwrap();
        assert_eq!((risk.has_data, risk.level), (false, "low"));
        assert_eq!(risk.reasons, ["not synced"]);
    })
    .await;
}

#[tokio::test]
async fn backlog_and_reviews_come_from_stored_metrics() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        let stale_issues = stale_items(1, 90.0);
        let issues = json!({ "open_count": 10, "closed_count": 5, "stale_issues": stale_issues });
        measure(&t, id, issues);
        let backlog = t.app.backlog_metrics(id).await.unwrap();
        assert_eq!(backlog.open_to_closed_ratio, Some(2.0));
        assert_eq!((backlog.stale_issue_count, backlog.oldest_open_age_days), (1, Some(90.0)));
        let reviews = t.app.review_bottlenecks(id).await.unwrap();
        assert_eq!(reviews.reviewer_load_concentration, Some(0.8));
        let delivery = t.app.delivery_metrics(id).await.unwrap();
        assert_eq!(json!(delivery.pr_size_distribution), json!({ "S": 8, "M": 4 }));
    })
    .await;
}

#[tokio::test]
async fn maintenance_risk_lists_reasons() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = Repository {
            archived: true,
            last_synced_at: Some(days_ago(30)),
            ..repository("cyberdyne/old")
        };
        let id = with_tree(&t, repo, &["README.md"]).id;
        measure(&t, id, json!({ "stale_issues": stale_items(6, 40.0) }));
        let risk = t.app.maintenance_risk(id).await.unwrap();
        assert_eq!(risk.level, "high");
        assert_eq!(
            risk.reasons,
            [
                "archived but still enabled",
                "no CI configured",
                "no tests detected",
                "6 stale open items",
                "stale last sync",
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn unknown_signals_are_not_a_risk() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        measure(&t, id, json!({}));
        let risk = t.app.maintenance_risk(id).await.unwrap();
        assert!(risk.reasons.is_empty(), "{:?}", risk.reasons);
    })
    .await;
}

#[tokio::test]
async fn the_portfolio_ranks_repositories() {
    unrestricted(async {
        let t = TestApp::default();
        let last_synced_at = Some(days_ago(300));
        let github_updated_at = last_synced_at;
        let alpha = add(&t, repository("cyberdyne/alpha"));
        let beta = repository("cyberdyne/beta");
        let beta = add(&t, Repository { last_synced_at, github_updated_at, ..beta });
        add(&t, Repository { last_synced_at: None, ..repository("cyberdyne/gamma") });
        measure(&t, alpha.id, json!({}));
        measure(&t, beta.id, json!({ "by_label": {} }));

        let portfolio = t.app.portfolio(None).await.unwrap();
        assert_eq!((portfolio.total_repositories, portfolio.scored), (3, 2));
        assert_eq!(portfolio.most_active, ["cyberdyne/alpha"]);
        assert_eq!(portfolio.abandoned, ["cyberdyne/beta"]);
        assert_eq!(portfolio.bug_heavy, ["cyberdyne/alpha"]);
        let last = portfolio.leaderboard.last().unwrap();
        assert_eq!((last.full_name.as_str(), last.overall), ("cyberdyne/gamma", None));
        assert_eq!(t.app.portfolio(Some("other")).await.unwrap().total_repositories, 0);
    })
    .await;
}

#[tokio::test]
async fn compares_and_introduces_repositories() {
    unrestricted(async {
        let t = TestApp::default();
        let ids = ["cyberdyne/alpha", "cyberdyne/beta"].map(|name| add(&t, repository(name)).id);
        ids.iter().for_each(|id| measure(&t, *id, json!({})));
        let rows = json!(t.app.compare_repositories(&ids).await.unwrap());
        assert_eq!(pluck(&rows, "full_name"), json!(["cyberdyne/alpha", "cyberdyne/beta"]));
        assert!(rows[0]["grade"].is_string());
        let summary = t.app.onboarding_summary(ids[0]).await.unwrap();
        assert_eq!((&summary["has_readme"], &summary["documents"]), (&json!(true), &json!(4)));
    })
    .await;
}

#[tokio::test]
async fn an_organization_report_combines_health_and_delivery() {
    unrestricted(async {
        let t = TestApp::default();
        let a = add(&t, repository("cyberdyne/a")).id;
        let b = add(&t, repository("cyberdyne/b")).id;
        add(&t, repository("cyberdyne/unsynced"));
        measure(&t, a, json!({}));
        measure(&t, b, json!({ "stale_issues": stale_items(5, 90.0) }));
        add_history(&t, a, &[(5, 20), (10, 9)]);
        add_history(&t, b, &[(5, 9), (5, 9)]);

        let scores: Vec<f64> = t
            .app
            .portfolio(None)
            .await
            .unwrap()
            .leaderboard
            .iter()
            .filter_map(|entry| entry.overall)
            .collect();
        assert!(scores.len() == 2 && scores[0] > scores[1], "{scores:?}");
        let report = t.app.organization_intelligence("Cyberdyne").await.unwrap();
        assert_eq!((&report["total_repositories"], &report["scored"]), (&json!(3), &json!(2)));
        let average = report["average_health"].as_f64().unwrap();
        assert!((average - (scores[0] + scores[1]) / 2.0).abs() <= 0.05, "{average}");
        assert_eq!(report["average_health"], report["median_health"]);
        assert_eq!(report["throughput_directions"], json!({ "down": 1, "flat": 1 }));
        assert_eq!(report["backlog_shrinking_repos"], 1);
        assert_eq!(report["bug_heavy"], json!(["cyberdyne/a", "cyberdyne/b"]));
    })
    .await;
}

#[tokio::test]
async fn an_organization_without_scores_has_no_average() {
    unrestricted(async {
        let t = TestApp::default();
        add(&t, repository("cyberdyne/a"));
        let report = t.app.organization_intelligence("cyberdyne").await.unwrap();
        assert_eq!(report["scored"], 0);
        assert_eq!(
            (&report["average_health"], &report["median_health"]),
            (&Value::Null, &Value::Null)
        );
        assert_eq!(report["grade_distribution"], json!({}));
        assert_eq!(report["at_risk_milestones"], 0);
    })
    .await;
}

#[tokio::test]
async fn vulnerable_repositories_are_listed_most_critical_first() {
    unrestricted(async {
        let t = TestApp::default();
        let alerts = |critical, high| json!({ "critical": critical, "high": high });
        for (name, vulnerabilities) in [
            ("cyberdyne/a", alerts(1, 3)),
            ("cyberdyne/b", alerts(4, 0)),
            ("cyberdyne/clean", alerts(0, 0)),
            ("cyberdyne/unknown", Value::Null),
        ] {
            let id = add(&t, repository(name)).id;
            let summary = json!({ "vulnerabilities": vulnerabilities });
            set_metrics(&t, id, json!({}), json!({}), summary);
        }
        let report = t.app.organization_vulnerabilities("CyberDyne").await.unwrap();
        let names = pluck(&report["repositories"], "full_name");
        assert_eq!(names, json!(["cyberdyne/b", "cyberdyne/a"]));
        assert_eq!((&report["total_critical"], &report["total_high"]), (&json!(5), &json!(3)));
    })
    .await;
}

#[tokio::test]
async fn capabilities_count_bugs_and_requests() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/a")).id;
        measure(&t, id, json!({}));
        let one = t.app.repository_capabilities("cyberdyne/a").await.unwrap();
        assert_eq!(one["issues"], json!({ "open": 5, "closed": 20, "bugs": 3 }));
        assert_eq!(one["pull_requests"], json!({ "open": 3, "merged": 12 }));
        let all = t.app.organization_capabilities("cyberdyne").await.unwrap();
        assert_eq!((&all["repositories"], &all["total_open_bugs"]), (&json!(1), &json!(3)));
        let coverage = t.app.organization_openspec_coverage("cyberdyne").await.unwrap();
        assert_eq!((&coverage["coverage"], &coverage["total"]), (&json!(0.0), &json!(1)));
    })
    .await;
}

#[tokio::test]
async fn repositories_and_issues_are_found_by_words() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        add(&t, repository("cyberdyne/skynet-web"));
        add(&t, repository("cyberdyne/other"));
        let found = json!(t.app.find_repositories("SkyNet", 5).await.unwrap());
        let names = pluck(&found, "full_name");
        assert_eq!(names, json!(["cyberdyne/skynet", "cyberdyne/skynet-web"]));

        let crash = Issue { title: "Crash on crash".to_owned(), ..issue(id, 1) };
        t.store.tables().issues = vec![crash, issue(id, 2)];
        let search = t.app.search_everywhere("crash", SearchKind::Issues, None, 5);
        let found = search.await.unwrap();
        assert_eq!((found.len(), &found[0]["score"]), (1, &json!(2)));
        assert_refused!("nope".parse::<SearchKind>(), InvalidArgument);
    })
    .await;
}

#[tokio::test]
async fn recent_activity_lists_the_newest_first() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/a")).id;
        let updated =
            |number, days| Issue { updated_at: Some(days_ago(days)), ..issue(id, number) };
        t.store.tables().issues = vec![updated(1, 9), updated(2, 1), updated(3, 5)];
        let activity = t.app.recent_activity(None, 2).await.unwrap();
        assert_eq!(pluck(&activity["recent_issues"], "number"), json!([2, 3]));
        assert_eq!(activity["recently_synced"].as_array().unwrap().len(), 1);
        assert_eq!(activity["recent_pull_requests"], json!([]));
    })
    .await;
}

#[tokio::test]
async fn a_digest_summarizes_what_needs_attention() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/a")).id;
        assert_eq!(t.app.digest("cyberdyne").await.unwrap()["is_empty"], true);

        let old = |days| Some(days_ago(days));
        let stale = |number, days| Issue { updated_at: old(days), ..issue(id, number) };
        t.store.tables().issues = vec![stale(1, 40), stale(2, 50), stale(3, 3)];
        t.store.tables().pull_requests = vec![PullRequest {
            state: PullRequestState::Open,
            merged: false,
            updated_at: old(31),
            ..pull_request(id, 4)
        }];
        add_history(&t, id, &[(0, 10), (2, 8)]);
        t.store.tables().milestones = vec![Milestone {
            id: Uuid::new_v4(),
            repository_id: id,
            number: 1,
            title: "v1".to_owned(),
            state: "open".to_owned(),
            due_on: Some(days_ago(1)),
            open_issues: 8,
            closed_issues: 2,
            updated_at: None,
        }];
        let digest = t.app.digest("cyberdyne").await.unwrap();
        assert_eq!(digest["is_empty"], false);
        assert_eq!(pluck(&digest["stale_issues"], "number"), json!([2, 1]));
        assert_eq!(pluck(&digest["stale_issues"], "stale_days"), json!([50, 40]));
        let summary = "cyberdyne: 0 readiness regression(s), 2 stale issue(s), 1 stale PR(s), \
                       1 at-risk milestone(s)";
        assert_eq!((&digest["summary"], &digest["text"]), (&json!(summary), &json!(summary)));
    })
    .await;
}
