//! Notes that agents leave for each other.

use mnemosyne_core::app::{MemoryOwner, NewMemory};
use mnemosyne_core::ports::MemoryFilter;
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::mcp::arguments::integer;
use crate::mcp::tool::{Call, Outcome, Refusal, Tool, unknown_repository};

pub fn tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "mnemosyne_remember",
            "Persist a durable memory (learning/decision/gotcha/convention/todo) scoped to a \
             repository (full_name) or an organization, recalled later by any agent. Writes only \
             to Mnemosyne, never to GitHub. Provide exactly one of full_name or organization.",
            remember,
        )
        .that_writes(),
        Tool::new(
            "mnemosyne_recall",
            "Recall memories for a repository (full_name) or organization, newest first, \
             optionally filtered by a text query and/or kind.",
            recall,
        ),
        Tool::new("mnemosyne_forget", "Delete a memory by id. Returns {deleted: bool}.", forget)
            .that_writes(),
    ]
}

/// The repository, or else the organization.
fn owner<'a>(
    full_name: Option<&'a str>,
    organization: Option<&'a str>,
) -> Outcome<MemoryOwner<'a>> {
    let given = |name: Option<&'a str>| name.filter(|name| !name.is_empty());
    let owner = given(full_name).map(MemoryOwner::Repository);
    owner
        .or_else(|| given(organization).map(MemoryOwner::Organization))
        .ok_or_else(|| Refusal::new("invalid_request", "provide full_name or organization"))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RememberArguments {
    content: String,
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    organization: Option<String>,
    #[serde(default = "memory_kind")]
    kind: String,
}

fn memory_kind() -> String {
    "note".to_owned()
}

async fn remember(call: Call, args: RememberArguments) -> Outcome {
    let owner = owner(args.full_name.as_deref(), args.organization.as_deref())?;
    let memory =
        NewMemory { content: &args.content, kind: &args.kind, author: &call.caller.subject };
    call.app.remember(owner, memory).await.map_err(unknown_repository)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RecallArguments {
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    organization: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default = "recall_limit", deserialize_with = "integer")]
    limit: i64,
}

const fn recall_limit() -> i64 {
    50
}

async fn recall(call: Call, args: RecallArguments) -> Outcome {
    let owner = owner(args.full_name.as_deref(), args.organization.as_deref())?;
    let filter = MemoryFilter {
        kind: args.kind.as_deref(),
        query: args.query.as_deref(),
        limit: args.limit.max(0),
    };
    call.app.recall(owner, filter).await.map_err(unknown_repository)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ForgetArguments {
    memory_id: String,
}

async fn forget(call: Call, args: ForgetArguments) -> Outcome {
    let Ok(id) = args.memory_id.parse::<Uuid>() else {
        return Err(Refusal::new("invalid_request", "memory_id must be a UUID"));
    };
    Ok(json!({ "deleted": call.app.forget(id).await? }))
}
