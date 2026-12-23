//! Source code, where the indexing mode captures it.

use mnemosyne_core::domain::entities::SourceFile;
use mnemosyne_core::domain::text::round_to;
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};

use super::repositories::SearchArguments;
use crate::mcp::arguments::{InFile, InRepository};
use crate::mcp::tool::{Call, Outcome, Refusal, Tool, to_json};

pub fn tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "mnemosyne_search_code",
            "Semantic search over a repository's source code (mode code_context/full_context).",
            search_code,
        ),
        Tool::new(
            "mnemosyne_get_symbol_context",
            "Look up source chunks defining a symbol by name.",
            symbol_context,
        ),
        Tool::new(
            "mnemosyne_get_file_content",
            "Get the captured content of a source file by path.",
            file_content,
        ),
        Tool::new(
            "mnemosyne_get_related_files",
            "Find files related to a given file via import/reference heuristics.",
            related_files,
        ),
        Tool::new(
            "mnemosyne_explain_repository_structure",
            "Summarize the tree, languages, important files, and (code modes) key symbols.",
            explain_structure,
        ),
    ]
}

async fn search_code(call: Call, args: SearchArguments) -> Outcome<Vec<Value>> {
    let repository = call.indexed(&args.full_name).await?;
    let limit = args.limit.clamp(1, 25);
    let matches = call.app.search_code(repository.id, &args.query, limit).await?;
    let results = matches.iter().map(|found| {
        json!({
            "path": found.path,
            "symbol_name": found.symbol_name,
            "chunk_type": found.chunk_type,
            "start_line": found.start_line,
            "end_line": found.end_line,
            "excerpt": found.excerpt,
            "score": round_to(found.score, 4),
        })
    });
    Ok(results.collect())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SymbolArguments {
    full_name: String,
    symbol_name: String,
}

async fn symbol_context(call: Call, args: SymbolArguments) -> Outcome<Vec<Value>> {
    let repository = call.indexed(&args.full_name).await?;
    let symbols = call.app.symbols(repository.id, Some(&args.symbol_name)).await?;
    symbols.iter().map(to_json).collect()
}

async fn find_file(call: &Call, args: &InFile) -> Outcome<SourceFile> {
    let InFile { full_name, path } = args;
    let repository = call.indexed(full_name).await?;
    let file = call.app.ports.files.get_by_path(repository.id, path).await?;
    file.ok_or_else(|| Refusal::not_found(format!("file '{path}' not found in '{full_name}'")))
}

async fn file_content(call: Call, args: InFile) -> Outcome {
    let file = find_file(&call, &args).await?;
    Ok(call.app.file_content(file.repository_id, file.id, Some(&call.caller)).await?)
}

async fn related_files(call: Call, args: InFile) -> Outcome {
    let file = find_file(&call, &args).await?;
    Ok(call.app.related_files(file.repository_id, file.id).await?)
}

async fn explain_structure(call: Call, args: InRepository) -> Outcome {
    let repository = call.indexed(&args.full_name).await?;
    Ok(call.app.explain_structure(repository.id).await?)
}
