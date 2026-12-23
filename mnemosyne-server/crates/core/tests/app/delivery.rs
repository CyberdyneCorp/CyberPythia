use mnemosyne_core::domain::entities::{Issue, Milestone, PullRequest, Repository, now};
use mnemosyne_core::domain::enums::{IssueState, PullRequestState};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::testing::{TestApp, days_ago, issue, pull_request, repository};
use serde_json::json;
use uuid::Uuid;

use crate::{add, add_history, assert_refused, set_metrics};

fn labelled(repository_id: Uuid, number: i64, label: &str) -> Issue {
    let state = IssueState::Closed;
    Issue { state, labels: vec![label.to_owned()], ..issue(repository_id, number) }
}

fn assigned(repository_id: Uuid, number: i64, assignees: &[&str]) -> Issue {
    let assignees = assignees.iter().map(|a| (*a).to_owned()).collect();
    Issue { assignees, labels: vec!["bug".to_owned()], ..issue(repository_id, number) }
}

fn milestone(repository_id: Uuid, open_issues: i64, closed_issues: i64) -> Milestone {
    Milestone {
        id: Uuid::new_v4(),
        repository_id,
        number: 1,
        title: "v1".to_owned(),
        state: "open".to_owned(),
        due_on: Some(days_ago(-1)),
        open_issues,
        closed_issues,
        updated_at: None,
    }
}

#[tokio::test]
async fn flow_measures_speed_and_age() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        for (number, age) in (1..).zip([1, 5, 20, 100]) {
            let created_at = Some(days_ago(age));
            t.store.tables().issues.push(Issue { created_at, ..issue(id, number) });
        }
        for number in 10..13 {
            t.store.tables().issues.push(Issue {
                state: IssueState::Closed,
                created_at: Some(days_ago(number - 8)),
                closed_at: Some(now()),
                ..issue(id, number)
            });
        }
        let open = PullRequest {
            state: PullRequestState::Open,
            merged: false,
            merged_at: None,
            ..pull_request(id, 2)
        };
        t.store.tables().pull_requests = vec![pull_request(id, 1), open];

        let flow = t.app.delivery_flow(id).await.unwrap();
        assert!(flow.has_data);
        assert_eq!((flow.wip_issues, flow.wip_prs), (4, 1));
        assert_eq!(flow.issue_aging.values().sum::<i64>(), 4);
        assert_eq!(flow.issue_aging["90+"], 1);
        assert_eq!((flow.resolution_seconds.n, flow.merge_seconds.n), (3, 1));
    })
    .await;
}

#[tokio::test]
async fn issues_without_label_or_assignee_are_untriaged() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        t.store.tables().issues = vec![issue(id, 1), assigned(id, 2, &["x"])];
        assert_eq!(t.app.delivery_flow(id).await.unwrap().untriaged_issues, 1);
    })
    .await;
}

#[tokio::test]
async fn reports_without_data_say_so() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        assert!(!t.app.delivery_flow(id).await.unwrap().has_data);
        assert!(!t.app.work_mix(id).await.unwrap().has_data);
        assert!(!t.app.quality_signals(id).await.unwrap().has_data);
        assert!(!t.app.team_load(id).await.unwrap().has_data);

        add_history(&t, id, &[(5, 20)]);
        let trend = t.app.throughput_trend(id).await.unwrap();
        assert_eq!(
            (trend.has_data, trend.reason.as_deref()),
            (false, Some("insufficient history"))
        );
        assert!(!t.app.backlog_forecast(id).await.unwrap().has_data);
    })
    .await;
}

#[tokio::test]
async fn unknown_and_disabled_repositories_are_refused() {
    unrestricted(async {
        let t = TestApp::default();
        assert_refused!(t.app.delivery_flow(Uuid::new_v4()).await, UnknownResource);
        let id = add(&t, Repository { enabled: false, ..repository("cyberdyne/a") }).id;
        assert_refused!(t.app.delivery_flow(id).await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn history_gives_a_trend_and_a_forecast() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        add_history(&t, id, &[(5, 20), (10, 15), (16, 9)]);
        let trend = t.app.throughput_trend(id).await.unwrap();
        assert_eq!(trend.points.len(), 2);
        assert_eq!((trend.points[0].closed_issues, trend.points[0].net_flow), (5, -5));
        assert_eq!(trend.points[0].date, "2026-07-02");

        let forecast = t.app.backlog_forecast(id).await.unwrap();
        assert_eq!(forecast.close_rate_per_day, Some(5.5));
        assert!(forecast.projected_days_to_clear.is_some());
        assert!(forecast.projected_clear_date.is_some() && forecast.reason.is_none());
    })
    .await;
}

#[tokio::test]
async fn a_growing_backlog_has_no_end_date() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        add_history(&t, id, &[(5, 10), (5, 20)]);
        let forecast = t.app.backlog_forecast(id).await.unwrap();
        assert_eq!(forecast.projected_days_to_clear, None);
        assert_eq!(forecast.reason.as_deref(), Some("backlog not shrinking"));
    })
    .await;
}

#[tokio::test]
async fn work_mix_and_quality_come_from_labels() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        let created_at = Some(days_ago(3));
        t.store.tables().issues = vec![
            Issue { reopened_count: 1, ..labelled(id, 1, "bug") },
            labelled(id, 2, "feature"),
            Issue { created_at, first_response_at: Some(now()), ..labelled(id, 3, "feature") },
            labelled(id, 4, "chore"),
        ];
        let mix = t.app.work_mix(id).await.unwrap();
        assert_eq!(
            json!(mix.distribution),
            json!({ "feature": 2, "bug": 1, "tech_debt": 1, "docs": 0, "other": 0 })
        );
        assert_eq!(mix.bug_ratio, Some(0.25));
        let quality = t.app.quality_signals(id).await.unwrap();
        assert_eq!((quality.bug_ratio, quality.reopened_rate), (Some(0.25), Some(0.25)));
        assert_eq!(quality.first_response_seconds.unwrap().n, 1);
    })
    .await;
}

#[tokio::test]
async fn team_load_finds_the_bus_factor() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        t.store.tables().issues =
            vec![assigned(id, 1, &["bob"]), assigned(id, 2, &["alice", "bob"])];
        for number in 1..=9 {
            let author = Some(if number == 9 { "bob" } else { "alice" }.to_owned());
            t.store.tables().pull_requests.push(PullRequest { author, ..pull_request(id, number) });
        }
        let load = t.app.team_load(id).await.unwrap();
        assert_eq!(json!(load.open_by_assignee).to_string(), r#"{"bob":2,"alice":1}"#);
        assert_eq!(load.reviews_by_reviewer["carol"], 9);
        assert_eq!(load.bus_factor, Some(1));
    })
    .await;
}

#[tokio::test]
async fn milestones_are_at_risk_when_the_projection_is_late() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        add_history(&t, id, &[(0, 10), (2, 8)]);
        t.store.tables().milestones = vec![milestone(id, 8, 2)];
        let late = t.app.milestone_progress(id).await.unwrap().remove(0);
        assert_eq!(late.percent_complete, Some(20.0));
        assert!(late.at_risk && late.projected_completion.is_some());

        t.store.tables().milestones = vec![milestone(id, 0, 2)];
        let done = t.app.milestone_progress(id).await.unwrap().remove(0);
        assert!(!done.at_risk && done.projected_completion.is_some());
    })
    .await;
}

#[tokio::test]
async fn the_scorecard_reads_stored_metrics() {
    unrestricted(async {
        let t = TestApp::default();
        let id = add(&t, repository("cyberdyne/skynet")).id;
        add(&t, repository("cyberdyne/unsynced"));
        set_metrics(
            &t,
            id,
            json!({ "median_resolution_seconds": 4.0 * 86_400.0 }),
            json!({}),
            json!({}),
        );
        add_history(&t, id, &[(5, 20), (10, 9)]);
        let board = t.app.delivery_scorecard(None).await.unwrap();
        assert_eq!(board.len(), 2);
        assert!(board[0].has_data);
        assert_eq!(board[0].median_cycle_days, Some(4.0));
        assert_eq!(board[0].throughput_direction, Some("down"));
        assert_eq!(board[0].backlog_shrinking, Some(true));
        assert!(!board[1].has_data);
        assert_eq!((board[1].median_cycle_days, board[1].throughput_direction), (None, None));
    })
    .await;
}
