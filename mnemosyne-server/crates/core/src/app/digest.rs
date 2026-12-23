use serde_json::{Value, json};

use super::App;
use crate::error::AppResult;

const STALE_LIMIT: usize = 10;
const STALE_DAYS: i64 = 30;

impl App {
    /// What needs attention in an organization, with a one-line summary.
    pub async fn digest(&self, organization: &str) -> AppResult<Value> {
        let organizations = Some(organization);
        let regressions = self.readiness_regressions(organization).await?;
        let issues = self.find_stale_issues(organizations, STALE_DAYS, STALE_LIMIT).await?;
        let prs = self.find_stale_pull_requests(organizations, STALE_DAYS, STALE_LIMIT).await?;
        let scorecard = self.delivery_scorecard(organizations).await?;
        let at_risk: usize = scorecard.iter().map(|entry| entry.at_risk_milestones).sum();
        let summary = format!(
            "{organization}: {} readiness regression(s), {} stale issue(s), {} stale PR(s), \
             {at_risk} at-risk milestone(s)",
            regressions.len(),
            issues.len(),
            prs.len()
        );
        Ok(json!({
            "organization": organization,
            "summary": summary,
            "text": summary, // Read by Slack.
            "is_empty": regressions.is_empty() && issues.is_empty() && prs.is_empty() && at_risk == 0,
            "regressions": regressions,
            "stale_issues": issues,
            "stale_prs": prs,
            "at_risk_milestones": at_risk,
        }))
    }
}
