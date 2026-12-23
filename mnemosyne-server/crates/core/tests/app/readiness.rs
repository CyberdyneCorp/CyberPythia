use chrono::NaiveDate;
use mnemosyne_core::domain::entities::{ReadinessSnapshot, Repository, now};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::testing::{TestApp, repository};
use serde_json::json;

use crate::{add, assert_refused};

fn snapshot(t: &TestApp, repository: &Repository, day: u32, gate: &str) {
    t.store.tables().readiness_history.push(ReadinessSnapshot {
        repository_id: repository.id,
        captured_on: NaiveDate::from_ymd_opt(2026, 7, day).unwrap(),
        captured_at: now(),
        gate: gate.to_owned(),
    });
}

#[tokio::test]
async fn records_one_gate_per_repository_and_day() {
    unrestricted(async {
        let t = TestApp::default();
        add(&t, repository("cyberdyne/a"));
        add(&t, repository("cyberdyne/b"));
        add(&t, Repository { enabled: false, ..repository("cyberdyne/c") });
        assert_eq!(t.app.record_readiness().await.unwrap(), 2);
        assert_eq!(t.app.record_readiness().await.unwrap(), 2);
        assert_eq!(t.store.tables().readiness_history.len(), 2);
    })
    .await;
}

#[tokio::test]
async fn a_dropped_gate_is_a_regression() {
    unrestricted(async {
        let t = TestApp::default();
        let dropped = add(&t, repository("cyberdyne/dropped"));
        let improved = add(&t, repository("cyberdyne/improved"));
        let new = add(&t, repository("cyberdyne/new"));
        for (repository, day, gate) in [
            (&dropped, 9, "MVP"),
            (&dropped, 8, "READY"),
            (&improved, 8, "MVP"),
            (&improved, 9, "READY"),
            (&new, 9, "MVP"),
        ] {
            snapshot(&t, repository, day, gate);
        }
        assert_eq!(
            t.app.organization_regressions("CyberDyne").await.unwrap(),
            json!({
                "organization": "CyberDyne",
                "regressions": [{
                    "repository_id": dropped.id,
                    "full_name": "cyberdyne/dropped",
                    "from_gate": "READY",
                    "to_gate": "MVP",
                    "date": "2026-07-09",
                }],
            })
        );
    })
    .await;
}

#[tokio::test]
async fn history_lists_gates_by_day() {
    unrestricted(async {
        let t = TestApp::default();
        let repo = add(&t, repository("cyberdyne/a"));
        snapshot(&t, &repo, 8, "MVP");
        assert_eq!(
            t.app.readiness_history("cyberdyne/a").await.unwrap(),
            json!({ "full_name": "cyberdyne/a", "history": [{ "date": "2026-07-08", "gate": "MVP" }] })
        );
        assert_refused!(t.app.readiness_history("cyberdyne/b").await, UnknownResource);
    })
    .await;
}

#[tokio::test]
async fn reports_the_gate_of_repositories() {
    unrestricted(async {
        let t = TestApp::default();
        add(&t, repository("cyberdyne/a"));
        add(&t, repository("other/b"));
        let one = t.app.repository_readiness("cyberdyne/a").await.unwrap();
        assert_eq!((&one["full_name"], &one["gate"]), (&json!("cyberdyne/a"), &json!("MVP")));
        let all = t.app.organization_readiness("Cyberdyne").await.unwrap();
        assert_eq!(all["total"], 1);
        assert_eq!(all["distribution"], json!({ "MVP": 1, "READY": 0, "DONE": 0 }));
        assert_eq!(all["repositories"][0]["missing_for_ready"], one["missing_for_ready"]);
    })
    .await;
}
