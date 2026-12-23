//! Context packs and answers from the indexed content.

use mnemosyne_core::app::FEATURE_DOCUMENT_PROMPT;
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::json;

use crate::mcp::arguments::InRepository;
use crate::mcp::tool::{Call, Outcome, Tool, to_json};

pub fn tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "mnemosyne_build_context_pack",
            "Build a task-specific context pack: relevant docs, OpenSpec changes, issues, PRs, \
             files, risks, and suggested next steps for an agent about to work on the task.",
            build_context_pack,
        ),
        Tool::new(
            "mnemosyne_answer_from_repo_context",
            "Answer a question about a repository using only indexed context, with citations.",
            answer,
        ),
        Tool::new(
            "mnemosyne_generate_feature_document",
            "Generate a Markdown document of the project's features/capabilities, grounded in \
             indexed docs/OpenSpec/code (with citations). For \"write up everything this project \
             does\".",
            generate_feature_document,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TaskArguments {
    full_name: String,
    task: String,
}

async fn build_context_pack(call: Call, args: TaskArguments) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let pack = call.app.context_pack(repository.id, &args.task).await?;
    call.record("mcp.context_pack", &args.full_name).await?;
    let content = pack.content;
    Ok(json!({
        "repository": args.full_name,
        "query": pack.query,
        "mode": pack.mode,
        "summary": content.repository_summary,
        "relevant_docs": content.relevant_docs,
        "relevant_openspec_changes": content.relevant_openspec_changes,
        "relevant_issues": content.relevant_issues,
        "relevant_pull_requests": content.relevant_pull_requests,
        "relevant_files": content.relevant_files,
        "risks": content.risks,
        "suggested_next_steps": content.suggested_next_steps,
        "excluded_categories": content.excluded_categories,
    }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct QuestionArguments {
    full_name: String,
    question: String,
}

async fn answer(call: Call, args: QuestionArguments) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let answer = call.app.ask(repository.id, &args.question).await?;
    call.record("mcp.ask", &args.full_name).await?;
    to_json(answer)
}

async fn generate_feature_document(call: Call, args: InRepository) -> Outcome {
    let repository = call.synced(&args.full_name).await?;
    let answer = call.app.ask(repository.id, FEATURE_DOCUMENT_PROMPT).await?;
    Ok(json!({
        "full_name": repository.full_name,
        "document": answer.answer,
        "sources": answer.sources,
        "grounded": answer.grounded,
    }))
}
