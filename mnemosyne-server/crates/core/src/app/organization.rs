use serde_json::{Value, json};

use super::App;
use super::metrics::integer;
use crate::domain::metrics::{Counts, mean, median};
use crate::domain::text::round1;
use crate::error::AppResult;

impl App {
    /// Portfolio and delivery of an organization in one report.
    pub async fn organization_intelligence(&self, organization: &str) -> AppResult<Value> {
        let portfolio = self.portfolio(Some(organization)).await?;
        let scorecard = self.delivery_scorecard(Some(organization)).await?;
        let scores: Vec<f64> = portfolio.leaderboard.iter().filter_map(|e| e.overall).collect();
        let at_risk: usize = scorecard.iter().map(|e| e.at_risk_milestones).sum();
        Ok(json!({
            "organization": organization,
            "total_repositories": portfolio.total_repositories,
            "scored": portfolio.scored,
            "average_health": mean(&scores).map(round1),
            "median_health": median(&scores).map(round1),
            "grade_distribution": tally(portfolio.leaderboard.iter().filter_map(|e| e.grade)),
            "at_risk_milestones": at_risk,
            "throughput_directions": tally(scorecard.iter().filter_map(|e| e.throughput_direction)),
            "backlog_shrinking_repos":
                scorecard.iter().filter(|e| e.backlog_shrinking == Some(true)).count(),
            "most_active": portfolio.most_active,
            "abandoned": portfolio.abandoned,
            "bug_heavy": portfolio.bug_heavy,
        }))
    }

    /// Repositories with open critical or high alerts, as of their last sync.
    pub async fn organization_vulnerabilities(&self, organization: &str) -> AppResult<Value> {
        let mut rows = Vec::new();
        for repository in self.enabled_repositories(Some(organization)).await? {
            let Some(metrics) = self.ports.metrics.get(repository.id).await? else { continue };
            let alerts = &metrics.summary["vulnerabilities"];
            let (critical, high) = (integer(alerts, "critical"), integer(alerts, "high"));
            if critical != 0 || high != 0 {
                rows.push((critical, high, repository));
            }
        }
        rows.sort_by(|(c1, h1, a), (c2, h2, b)| {
            (c2, h2).cmp(&(c1, h1)).then_with(|| a.full_name.as_str().cmp(b.full_name.as_str()))
        });
        let repositories: Vec<Value> = rows
            .iter()
            .map(|(critical, high, repository)| {
                json!({
                    "repository_id": repository.id,
                    "full_name": repository.full_name,
                    "critical": critical,
                    "high": high,
                })
            })
            .collect();
        Ok(json!({
            "organization": organization,
            "total_critical": rows.iter().map(|(critical, ..)| critical).sum::<i64>(),
            "total_high": rows.iter().map(|(_, high, _)| high).sum::<i64>(),
            "repositories": repositories,
        }))
    }
}

fn tally<'a>(names: impl Iterator<Item = &'a str>) -> Counts {
    let mut counts = Counts::new();
    for name in names {
        *counts.entry(name.to_owned()).or_default() += 1;
    }
    counts
}
