//! Issues and pull requests.

use mnemosyne_core::domain::entities::{Issue, PullRequest, Repository, iso_format, now};
use mnemosyne_core::domain::metrics::{StaleItem, issue_metrics, pull_request_metrics};
use mnemosyne_core::domain::relevance::keyword_score;
use mnemosyne_core::domain::text::round_to;
use mnemosyne_core::ports::{StoredMetrics, WorkItemFilter};
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::arguments::{InRepository, Numbered, integer, size};
use crate::mcp::tool::{Call, Listing, Outcome, Refusal, Tool, to_json};

pub fn tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "mnemosyne_list_issues",
            "List synced issues, optionally filtered by state (open|closed) or label.",
            list_issues,
        ),
        Tool::new("mnemosyne_get_issue", "Get one issue by number, including body.", get_issue),
        Tool::new(
            "mnemosyne_search_issues",
            "Keyword-search issues by title/body/labels, ranked by relevance.",
            search_issues,
        ),
        Tool::new(
            "mnemosyne_get_issue_resolution_metrics",
            "Issue metrics: avg/median resolution time, staleness, breakdowns.",
            async |call: Call, args: InRepository| {
                stored_metrics(&call, &args.full_name, |metrics| metrics.issue_metrics).await
            },
        ),
        Tool::new(
            "mnemosyne_list_pull_requests",
            "List synced pull requests, optionally filtered by state or author.",
            list_pull_requests,
        ),
        Tool::new(
            "mnemosyne_get_pull_request",
            "Get one pull request by number, including body.",
            get_pull_request,
        ),
        Tool::new(
            "mnemosyne_get_pr_review_metrics",
            "PR metrics: merge time, time-to-first-review, merge rate, size distribution.",
            async |call: Call, args: InRepository| {
                stored_metrics(&call, &args.full_name, |metrics| metrics.pr_metrics).await
            },
        ),
        Tool::new(
            "mnemosyne_find_stale_issues",
            "Open issues with no activity beyond the threshold, oldest first.",
            stale_issues,
        ),
        Tool::new(
            "mnemosyne_find_stale_prs",
            "Open pull requests with no activity beyond the threshold, oldest first.",
            stale_pull_requests,
        ),
        Tool::new(
            "mnemosyne_find_stale_issues_across_repos",
            "Open issues with no activity beyond the threshold, across all indexed repos (or one \
             `organization`), oldest first — portfolio-wide triage in one call.",
            stale_issues_everywhere,
        ),
        Tool::new(
            "mnemosyne_find_stale_prs_across_repos",
            "Open pull requests with no activity beyond the threshold, across all indexed repos \
             (or one `organization`), oldest first.",
            stale_pull_requests_everywhere,
        ),
        Tool::new(
            "mnemosyne_get_recent_activity",
            "Recent cross-repo activity: most recently synced repositories plus the latest \
             updated issues and pull requests (all indexed repos, or one `organization`).",
            recent_activity,
        ),
    ]
}

fn captures_work_items(repository: &Repository, what: &str) -> Outcome<()> {
    let mode = repository.indexing_mode;
    if mode.includes_issues_and_prs() {
        return Ok(());
    }
    let message = format!("indexing mode '{mode}' does not capture {what}");
    Err(Refusal::new("mode_excludes_content", message))
}

fn issue_json(issue: &Issue) -> Value {
    json!({
        "number": issue.number,
        "title": issue.title,
        "state": issue.state,
        "author": issue.author,
        "labels": issue.labels,
        "assignees": issue.assignees,
        "created_at": issue.created_at.map(iso_format),
        "closed_at": issue.closed_at.map(iso_format),
        "resolution_time_seconds": issue.resolution_seconds(),
        "comments_count": issue.comments_count,
    })
}

fn pull_request_json(pull_request: &PullRequest) -> Value {
    json!({
        "number": pull_request.number,
        "title": pull_request.title,
        "state": pull_request.state,
        "merged": pull_request.merged,
        "author": pull_request.author,
        "reviewers": pull_request.reviewers,
        "created_at": pull_request.created_at.map(iso_format),
        "merged_at": pull_request.merged_at.map(iso_format),
        "time_to_merge_seconds": pull_request.time_to_merge_seconds(),
        "time_to_first_review_seconds": pull_request.time_to_first_review_seconds(),
        "additions": pull_request.additions,
        "deletions": pull_request.deletions,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IssueFilter {
    full_name: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    label: Option<String>,
}

async fn list_issues(call: Call, args: IssueFilter) -> Outcome<Vec<Value>> {
    let repository = call.synced(&args.full_name).await?;
    captures_work_items(&repository, "issues")?;
    let filter = WorkItemFilter {
        state: args.state.as_deref(),
        label: args.label.as_deref(),
        ..WorkItemFilter::default()
    };
    let issues = call.app.ports.issues.list(repository.id, filter).await?;
    Ok(issues.iter().map(issue_json).collect())
}

async fn get_issue(call: Call, Numbered { full_name, number }: Numbered) -> Outcome {
    let repository = call.synced(&full_name).await?;
    let Some(issue) = call.app.ports.issues.get_by_number(repository.id, number).await? else {
        return Err(Refusal::not_found(format!("issue #{number} not found in '{full_name}'")));
    };
    let mut result = issue_json(&issue);
    result["body"] = issue.body.into();
    Ok(result)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IssueSearch {
    full_name: String,
    query: String,
    #[serde(default = "issue_limit", deserialize_with = "integer")]
    limit: i64,
}

const fn issue_limit() -> i64 {
    10
}

async fn search_issues(call: Call, args: IssueSearch) -> Outcome<Vec<Value>> {
    let repository = call.synced(&args.full_name).await?;
    let filter = WorkItemFilter { with_body: true, ..WorkItemFilter::default() };
    let issues = call.app.ports.issues.list(repository.id, filter).await?;
    let score = |issue: &Issue| {
        let labels = issue.labels.join(" ");
        let fields =
            [(Some(issue.title.as_str()), 2.0), (issue.body.as_deref(), 1.0), (Some(&labels), 1.0)];
        keyword_score(&args.query, &fields)
    };
    let mut found: Vec<(f64, &Issue)> =
        issues.iter().map(|issue| (score(issue), issue)).filter(|(s, _)| *s > 0.0).collect();
    found.sort_by(|(left, _), (right, _)| right.total_cmp(left));
    let results = found.into_iter().take(size(args.limit).max(1)).map(|(score, issue)| {
        let mut result = issue_json(issue);
        result["score"] = round_to(score, 4).into();
        result
    });
    Ok(results.collect())
}

async fn stored_metrics(
    call: &Call,
    full_name: &str,
    select: fn(StoredMetrics) -> Value,
) -> Outcome {
    let repository = call.synced(full_name).await?;
    let metrics = call.app.ports.metrics.get(repository.id).await?;
    let metrics = metrics.ok_or_else(|| Refusal::not_found("metrics not computed yet"))?;
    let computed_at = iso_format(metrics.computed_at);
    let mut selected = select(metrics);
    selected["computed_at"] = computed_at.into();
    Ok(selected)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PullRequestFilter {
    full_name: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    author: Option<String>,
}

async fn list_pull_requests(call: Call, args: PullRequestFilter) -> Outcome<Vec<Value>> {
    let repository = call.synced(&args.full_name).await?;
    captures_work_items(&repository, "pull requests")?;
    let filter = WorkItemFilter {
        state: args.state.as_deref(),
        author: args.author.as_deref(),
        ..WorkItemFilter::default()
    };
    let pull_requests = call.app.ports.pull_requests.list(repository.id, filter).await?;
    Ok(pull_requests.iter().map(pull_request_json).collect())
}

async fn get_pull_request(call: Call, Numbered { full_name, number }: Numbered) -> Outcome {
    let repository = call.synced(&full_name).await?;
    let found = call.app.ports.pull_requests.get_by_number(repository.id, number).await?;
    let Some(pull_request) = found else {
        return Err(Refusal::not_found(format!("PR #{number} not found in '{full_name}'")));
    };
    let mut result = pull_request_json(&pull_request);
    result["body"] = pull_request.body.into();
    Ok(result)
}

// -- stale work and activity ------------------------------------------------------------------

const fn stale_days() -> i64 {
    30
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StaleArguments {
    full_name: String,
    #[serde(default = "stale_days", deserialize_with = "integer")]
    threshold_days: i64,
}

const OPEN: WorkItemFilter<'static> =
    WorkItemFilter { state: Some("open"), label: None, author: None, with_body: false };

fn stale_json(items: &[StaleItem]) -> Outcome<Vec<Value>> {
    items.iter().map(to_json).collect()
}

async fn stale_issues(call: Call, args: StaleArguments) -> Outcome<Vec<Value>> {
    let repository = call.synced(&args.full_name).await?;
    let issues = call.app.ports.issues.list(repository.id, OPEN).await?;
    stale_json(&issue_metrics(&issues, now(), args.threshold_days).stale_issues)
}

async fn stale_pull_requests(call: Call, args: StaleArguments) -> Outcome<Vec<Value>> {
    let repository = call.synced(&args.full_name).await?;
    let pull_requests = call.app.ports.pull_requests.list(repository.id, OPEN).await?;
    stale_json(&pull_request_metrics(&pull_requests, now(), args.threshold_days).stale_prs)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StaleEverywhereArguments {
    #[serde(default)]
    organization: Option<String>,
    #[serde(default = "stale_days", deserialize_with = "integer")]
    threshold_days: i64,
    #[serde(default = "stale_limit", deserialize_with = "integer")]
    limit: i64,
}

const fn stale_limit() -> i64 {
    50
}

async fn stale_issues_everywhere(call: Call, args: StaleEverywhereArguments) -> Outcome<Listing> {
    let StaleEverywhereArguments { organization, threshold_days, limit } = args;
    let organization = organization.as_deref();
    Ok(Listing(call.app.find_stale_issues(organization, threshold_days, size(limit)).await?))
}

async fn stale_pull_requests_everywhere(
    call: Call,
    args: StaleEverywhereArguments,
) -> Outcome<Listing> {
    let StaleEverywhereArguments { organization, threshold_days, limit } = args;
    let stale = call
        .app
        .find_stale_pull_requests(organization.as_deref(), threshold_days, size(limit))
        .await?;
    Ok(Listing(stale))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ActivityArguments {
    #[serde(default)]
    organization: Option<String>,
    #[serde(default = "activity_limit", deserialize_with = "integer")]
    limit: i64,
}

const fn activity_limit() -> i64 {
    15
}

async fn recent_activity(call: Call, args: ActivityArguments) -> Outcome {
    Ok(call.app.recent_activity(args.organization.as_deref(), size(args.limit)).await?)
}
