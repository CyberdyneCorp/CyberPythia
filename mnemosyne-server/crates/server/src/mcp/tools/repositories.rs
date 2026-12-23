//! Finding repositories, and what was captured from them.

use std::collections::BTreeMap;

use mnemosyne_core::app::SearchKind;
use mnemosyne_core::domain::entities::{Repository, iso_format};
use mnemosyne_core::domain::enums::DocumentType;
use mnemosyne_core::domain::text::round_to;
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::arguments::{InOrganization, InRepository, Nothing, integer, size};
use crate::mcp::tool::{Call, Listing, Outcome, Refusal, Tool};

pub fn tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "mnemosyne_list_repositories",
            "List repositories indexed by Mnemosyne with sync freshness.",
            list_repositories,
        ),
        Tool::new(
            "mnemosyne_list_organizations",
            "List the organizations Mnemosyne has discovered, with repository counts.",
            list_organizations,
        ),
        Tool::new(
            "mnemosyne_list_organization_repositories",
            "List every repository discovered in an organization (readable by the credential).",
            list_organization_repositories,
        ),
        Tool::new(
            "mnemosyne_find_repositories",
            "Fuzzy-find indexed repositories by name/description/language.\n\n\
             Use this to resolve a vague reference (e.g. \"the auth repo\") into the exact \
             `owner/name` other tools expect, when you don't already know it.",
            find_repositories,
        ),
        Tool::new(
            "mnemosyne_get_repository_summary",
            "Get the indexed summary of a repository: metadata, docs presence, headline metrics.",
            summary,
        ),
        Tool::new(
            "mnemosyne_get_repository_metrics",
            "Raw computed metrics snapshot for a repository (issue/PR/doc counts, cycle times, \
             label breakdowns) — the unscored inputs behind the health/delivery tools.",
            metrics,
        ),
        Tool::new(
            "mnemosyne_get_repository_tree",
            "Get the captured file tree (mode code_metadata only).",
            tree,
        ),
        Tool::new("mnemosyne_get_readme", "Get the repository README content.", readme),
        Tool::new(
            "mnemosyne_get_docs_index",
            "List captured documentation files (path, type, title) for a repository.",
            docs_index,
        ),
        Tool::new(
            "mnemosyne_search_docs",
            "Semantic search over a repository's documentation.",
            search_docs,
        ),
        Tool::new(
            "mnemosyne_get_openspec_context",
            "Get the repository's OpenSpec changes (proposal/design/tasks, status).",
            openspec_context,
        ),
        Tool::new(
            "mnemosyne_search_all",
            "Search across many repositories at once (not one repo). kind: docs | code | issues.\
             \n\ndocs/code are semantic; issues are keyword-ranked. Scope to one `organization` \
             or omit for all indexed repos. Each result carries its repository `full_name`.",
            search_all,
        ),
    ]
}

fn synced_at(repository: &Repository) -> Option<String> {
    repository.last_synced_at.map(iso_format)
}

async fn list_repositories(call: Call, _: Nothing) -> Outcome<Listing> {
    let repositories = call.app.list_repositories(true, None).await?;
    let entries = repositories.iter().map(|r| {
        json!({
            "full_name": r.full_name,
            "description": r.description,
            "primary_language": r.primary_language,
            "indexing_mode": r.indexing_mode,
            "last_synced_at": synced_at(r),
        })
    });
    Ok(Listing(entries.collect()))
}

async fn list_organizations(call: Call, _: Nothing) -> Outcome<Listing> {
    // By login in lower case, because the order ignores case.
    let mut organizations = BTreeMap::<(String, String), (usize, usize)>::new();
    for repository in call.app.list_repositories(false, None).await? {
        let login = repository.full_name.owner().to_owned();
        let (total, indexed) = organizations.entry((login.to_lowercase(), login)).or_default();
        *total += 1;
        *indexed += usize::from(repository.enabled);
    }
    let entries = organizations.into_iter().map(|((_, login), (total, indexed))| {
        json!({ "login": login, "total_repos": total, "indexed_repos": indexed })
    });
    Ok(Listing(entries.collect()))
}

async fn list_organization_repositories(call: Call, args: InOrganization) -> Outcome<Listing> {
    let repositories = call.app.list_repositories(false, Some(&args.organization)).await?;
    let entries = repositories.iter().map(|r| {
        json!({
            "full_name": r.full_name,
            "description": r.description,
            "primary_language": r.primary_language,
            "indexed": r.enabled,
            "indexing_mode": r.indexing_mode,
            "last_synced_at": synced_at(r),
        })
    });
    Ok(Listing(entries.collect()))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindArguments {
    query: String,
    #[serde(default = "find_limit", deserialize_with = "integer")]
    limit: i64,
}

const fn find_limit() -> i64 {
    10
}

async fn find_repositories(call: Call, args: FindArguments) -> Outcome<Listing> {
    Ok(Listing(call.app.find_repositories(&args.query, size(args.limit)).await?))
}

async fn summary(call: Call, args: InRepository) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let metrics = call.app.ports.metrics.get(repository.id).await?;
    Ok(json!({
        "full_name": repository.full_name,
        "description": repository.description,
        "primary_language": repository.primary_language,
        "default_branch": repository.default_branch,
        "indexing_mode": repository.indexing_mode,
        "last_synced_at": synced_at(&repository),
        "summary": metrics.map(|metrics| metrics.summary),
    }))
}

async fn metrics(call: Call, args: InRepository) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let Some(metrics) = call.app.ports.metrics.get(repository.id).await? else {
        let message = format!("repository '{}' has no computed metrics yet", args.full_name);
        return Err(Refusal::new("no_metrics", message));
    };
    Ok(json!({
        "full_name": repository.full_name,
        "metrics": {
            "issue_metrics": metrics.issue_metrics,
            "pr_metrics": metrics.pr_metrics,
            "summary": metrics.summary,
            "computed_at": iso_format(metrics.computed_at),
        },
    }))
}

async fn tree(call: Call, args: InRepository) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let mode = repository.indexing_mode;
    if !mode.includes_file_tree() {
        let message = format!("indexing mode '{mode}' does not capture file trees");
        return Err(Refusal::new("mode_excludes_content", message));
    }
    let files = call.app.ports.files.list_without_content(repository.id).await?;
    let files: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "path": file.path,
                "language": file.language,
                "size_bytes": file.size_bytes,
                "important_kind": file.important_kind,
            })
        })
        .collect();
    Ok(json!({ "full_name": args.full_name, "files": files }))
}

async fn readme(call: Call, args: InRepository) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let documents = &call.app.ports.documents;
    let listed = documents.list_without_content(repository.id).await?;
    let readme = match listed.iter().find(|document| document.kind == DocumentType::Readme) {
        Some(document) => documents.get(document.id).await?,
        None => None,
    };
    let readme = readme.ok_or_else(|| {
        Refusal::not_found(format!("no README captured for '{}'", args.full_name))
    })?;
    Ok(json!({ "path": readme.path, "title": readme.title, "content": readme.content }))
}

async fn docs_index(call: Call, args: InRepository) -> Outcome<Vec<Value>> {
    let repository = call.synced(&args.full_name).await?;
    let documents = call.app.ports.documents.list_without_content(repository.id).await?;
    let entries = documents.iter().map(|document| {
        json!({
            "path": document.path,
            "type": document.kind,
            "title": document.title,
            "quarantined": document.quarantined,
        })
    });
    Ok(entries.collect())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchArguments {
    pub full_name: String,
    pub query: String,
    #[serde(default = "search_limit", deserialize_with = "integer")]
    pub limit: i64,
}

const fn search_limit() -> i64 {
    8
}

async fn search_docs(call: Call, args: SearchArguments) -> Outcome<Vec<Value>> {
    let repository = call.synced(&args.full_name).await?;
    let limit = args.limit.clamp(1, 25);
    let matches = call.app.search_documents(repository.id, &args.query, limit).await?;
    let results = matches.iter().map(|found| {
        json!({
            "path": found.path,
            "title": found.title,
            "doc_type": found.doc_type,
            "excerpt": found.excerpt,
            "score": round_to(found.score, 4),
        })
    });
    Ok(results.collect())
}

async fn openspec_context(call: Call, args: InRepository) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let changes = call.app.ports.openspec.list_by_repository(repository.id).await?;
    let changes: Vec<Value> = changes
        .iter()
        .map(|change| {
            json!({
                "change_id": change.change_id,
                "status": change.status,
                "path": change.path,
                "proposal": change.proposal,
                "design": change.design,
                "tasks": change.tasks,
                "affected_specs": change.affected_specs,
            })
        })
        .collect();
    Ok(json!({ "full_name": args.full_name, "changes": changes }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchAllArguments {
    query: String,
    #[serde(default = "search_kind")]
    kind: String,
    #[serde(default)]
    organization: Option<String>,
    #[serde(default = "search_limit", deserialize_with = "integer")]
    limit: i64,
}

fn search_kind() -> String {
    "docs".to_owned()
}

async fn search_all(call: Call, args: SearchAllArguments) -> Outcome<Vec<Value>> {
    let kind: SearchKind =
        args.kind.parse().map_err(|error| Refusal::new("invalid_kind", format!("{error}")))?;
    let organization = args.organization.as_deref();
    Ok(call.app.search_everywhere(&args.query, kind, organization, size(args.limit)).await?)
}
