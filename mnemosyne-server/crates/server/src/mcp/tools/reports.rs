//! Engineering metrics of repositories, organizations and the whole portfolio.

use std::sync::Arc;

use mnemosyne_core::App;
use mnemosyne_core::error::AppResult;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::mcp::arguments::{InOrganization, InRepository, MaybeInOrganization};
use crate::mcp::tool::{Call, Listing, Outcome, Tool, about, to_json, unknown_repository};

pub fn tools() -> Vec<Tool> {
    let mut tools = health_reports();
    tools.extend(delivery_reports());
    tools.extend(capability_reports());
    tools.extend(organization_reports());
    tools.extend(portfolio_reports());
    tools
}

/// A tool with a report about one repository, which gets the repository's name.
fn repository_report<T, F>(
    name: &'static str,
    description: &'static str,
    report: impl Fn(Arc<App>, Uuid) -> F + Clone + Send + Sync + 'static,
) -> Tool
where
    T: Serialize + Send,
    F: Future<Output = AppResult<T>> + Send + 'static,
{
    Tool::new(name, description, move |call: Call, args: InRepository| {
        let report = report.clone();
        async move {
            let repository = call.indexed(&args.full_name).await?;
            about(&args.full_name, report(call.app, repository.id).await?)
        }
    })
}

/// A tool with a report about one organization.
fn organization_report<F>(
    name: &'static str,
    description: &'static str,
    report: impl Fn(Arc<App>, String) -> F + Send + Sync + 'static,
) -> Tool
where
    F: Future<Output = AppResult<Value>> + Send + 'static,
{
    Tool::new(name, description, move |call: Call, args: InOrganization| {
        let report = report(call.app, args.organization);
        async move { Ok(report.await?) }
    })
}

fn health_reports() -> Vec<Tool> {
    vec![
        repository_report(
            "mnemosyne_get_repository_health",
            "Health score (0-100), grade, component breakdown, and findings for a repository.",
            |app, id| async move { app.repository_health(id).await },
        ),
        repository_report(
            "mnemosyne_get_delivery_metrics",
            "Delivery analytics: merge rate, median merge/resolution time, PR size distribution.",
            |app, id| async move { app.delivery_metrics(id).await },
        ),
        repository_report(
            "mnemosyne_get_backlog_metrics",
            "Backlog analytics: open/stale issues, open-to-closed ratio, oldest open age.",
            |app, id| async move { app.backlog_metrics(id).await },
        ),
        repository_report(
            "mnemosyne_get_review_bottlenecks",
            "Review bottlenecks: slow/absent-review PRs and reviewer-load concentration.",
            |app, id| async move { app.review_bottlenecks(id).await },
        ),
        repository_report(
            "mnemosyne_get_maintenance_risk",
            "Maintenance-risk level (low/medium/high) with the reasons that raised it.",
            |app, id| async move { app.maintenance_risk(id).await },
        ),
        repository_report(
            "mnemosyne_generate_onboarding_summary",
            "Newcomer brief: health, docs/OpenSpec presence, and top findings for a repository.",
            |app, id| async move { app.onboarding_summary(id).await },
        ),
    ]
}

fn delivery_reports() -> Vec<Tool> {
    vec![
        repository_report(
            "mnemosyne_get_flow_metrics",
            "Flow: cycle/lead-time percentiles (p50/p85/p95), WIP, aging, untriaged backlog.",
            |app, id| async move { app.delivery_flow(id).await },
        ),
        repository_report(
            "mnemosyne_get_throughput_trend",
            "Throughput and net-flow over the metrics time-series (needs accrued history).",
            |app, id| async move { app.throughput_trend(id).await },
        ),
        repository_report(
            "mnemosyne_get_backlog_forecast",
            "Projected backlog-clear date from the trailing close rate (or why there is none).",
            |app, id| async move { app.backlog_forecast(id).await },
        ),
        repository_report(
            "mnemosyne_get_work_mix",
            "Work-mix: feature / bug / tech-debt / docs distribution and the bug ratio.",
            |app, id| async move { app.work_mix(id).await },
        ),
        repository_report(
            "mnemosyne_get_quality_signals",
            "Quality: bug ratio, reopened-issue rate, and time-to-first-response percentiles.",
            |app, id| async move { app.quality_signals(id).await },
        ),
        repository_report(
            "mnemosyne_get_team_load",
            "Team load per assignee, reviewer load, and bus-factor risk (no per-person ranking).",
            |app, id| async move { app.team_load(id).await },
        ),
        repository_report(
            "mnemosyne_get_milestone_progress",
            "Per-milestone percent complete and projected completion vs. due date.",
            |app, id| async move { Ok(json!({ "milestones": app.milestone_progress(id).await? })) },
        ),
    ]
}

fn capability_reports() -> Vec<Tool> {
    vec![
        Tool::new(
            "mnemosyne_get_repository_capabilities",
            "What a project does, in one call: capabilities (OpenSpec spec areas), documentation \
             topics, open/closed issue counts, **bug count**, and PR counts.\n\n\
             Answers PM/PO questions like \"which capabilities does this project have?\" and \
             \"how many bugs does it have?\" without several tool calls.",
            async |call: Call, args: InRepository| {
                let report = call.app.repository_capabilities(&args.full_name).await;
                report.map_err(unknown_repository)
            },
        ),
        Tool::new(
            "mnemosyne_get_repository_readiness",
            "Classify a repository as MVP / READY / DONE from observable signals (CI, tests, \
             OpenSpec/ADRs, issues/PRs, docs, dependency hygiene, security scanning), with a \
             per-check met/missing/unknown breakdown. 'unknown' means the signal needs a \
             code-indexing mode (file tree) to detect.",
            async |call: Call, args: InRepository| {
                let report = call.app.repository_readiness(&args.full_name).await;
                report.map_err(unknown_repository)
            },
        ),
        Tool::new(
            "mnemosyne_get_readiness_history",
            "A repository's readiness-gate trend over time (dated MVP/READY/DONE points), \
             recorded daily. Empty until the daily job has run at least once.",
            async |call: Call, args: InRepository| {
                let report = call.app.readiness_history(&args.full_name).await;
                report.map_err(unknown_repository)
            },
        ),
    ]
}

fn organization_reports() -> Vec<Tool> {
    vec![
        organization_report(
            "mnemosyne_get_organization_intelligence",
            "One-call health + delivery rollup for an organization.\n\n\
             Aggregates the org's repositories: count, scored count, average/median health, \
             grade distribution, at-risk milestone total, throughput directions, and the \
             most-active / abandoned / bug-heavy lists — so an agent can answer \"how is this \
             org doing overall?\" without looping every repository.",
            |app, name| async move { app.organization_intelligence(&name).await },
        ),
        organization_report(
            "mnemosyne_get_organization_capabilities",
            "What an organization can do right now: the union of capabilities across its indexed \
             repositories, total open bugs, and a per-project capability brief.",
            |app, name| async move { app.organization_capabilities(&name).await },
        ),
        organization_report(
            "mnemosyne_get_organization_readiness",
            "Readiness distribution (MVP/READY/DONE counts) for an organization plus each \
             repository's gate and what it's missing to reach READY.",
            |app, name| async move { app.organization_readiness(&name).await },
        ),
        organization_report(
            "mnemosyne_get_readiness_regressions",
            "Repositories in an organization whose latest readiness gate dropped below the \
             previous recorded gate (e.g. READY->MVP), with from/to gate and the date.",
            |app, name| async move { app.organization_regressions(&name).await },
        ),
        organization_report(
            "mnemosyne_get_organization_vulnerabilities",
            "Repositories in an organization with open critical/high Dependabot alerts, \
             most-critical first, plus org totals. Captured during sync (best-effort — needs a \
             credential with security-alerts read; repos without the signal are omitted).",
            |app, name| async move { app.organization_vulnerabilities(&name).await },
        ),
        organization_report(
            "mnemosyne_get_organization_digest",
            "One-call attention digest for an organization: readiness regressions, oldest stale \
             issues/PRs, at-risk milestone count, and a human-readable summary line.",
            |app, name| async move { app.digest(&name).await },
        ),
        Tool::new(
            "mnemosyne_list_repositories_with_openspec",
            "Indexed repositories in an organization that have OpenSpec (per the latest sync).",
            |call: Call, args: InOrganization| openspec_coverage(call, args, "with_openspec"),
        ),
        Tool::new(
            "mnemosyne_list_repositories_missing_openspec",
            "Indexed repositories in an organization with no OpenSpec detected (adoption targets).",
            |call: Call, args: InOrganization| openspec_coverage(call, args, "without_openspec"),
        ),
    ]
}

async fn openspec_coverage(
    call: Call,
    args: InOrganization,
    list: &'static str,
) -> Outcome<Listing> {
    let mut coverage = call.app.organization_openspec_coverage(&args.organization).await?;
    match coverage[list].take() {
        Value::Array(repositories) => Ok(Listing(repositories)),
        _ => Err(anyhow::anyhow!("the coverage report has no list '{list}'").into()),
    }
}

fn portfolio_reports() -> Vec<Tool> {
    vec![
        Tool::new(
            "mnemosyne_get_portfolio_overview",
            "Cross-repo overview: health leaderboard, most-active, abandoned, bug-heavy repos.\
             \n\nPass `organization` (owner login) to scope the overview to one org; omit for all \
             indexed repositories.",
            async |call: Call, args: MaybeInOrganization| {
                to_json(call.app.portfolio(args.organization.as_deref()).await?)
            },
        ),
        Tool::new(
            "mnemosyne_get_delivery_scorecard",
            "Portfolio delivery scorecard: predictability, throughput direction, backlog, risk.\
             \n\nPass `organization` (owner login) to scope to one org; omit for all repos.",
            async |call: Call, args: MaybeInOrganization| {
                let scorecard = call.app.delivery_scorecard(args.organization.as_deref()).await?;
                Ok(json!({ "scorecard": scorecard }))
            },
        ),
        Tool::new(
            "mnemosyne_compare_repositories",
            "Compare repositories by health grade and key delivery metrics, side by side.",
            compare_repositories,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CompareArguments {
    full_names: Vec<String>,
}

async fn compare_repositories(call: Call, args: CompareArguments) -> Outcome {
    let mut ids = Vec::new();
    for full_name in &args.full_names {
        ids.push(call.indexed(full_name).await?.id);
    }
    Ok(json!({ "comparison": call.app.compare_repositories(&ids).await? }))
}
