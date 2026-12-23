use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;
use serde_json::{Value, json};
use uuid::Uuid;

use super::App;
use crate::domain::entities::{Repository, SourceFile, Symbol};
use crate::domain::identity::CallerIdentity;
use crate::domain::text::{basename, static_regex};
use crate::error::{AppError, AppResult};
use crate::ports::{CodeMatch, SearchScope};

const MAX_IMPORTANT_FILES: usize = 50;
const MAX_KEY_SYMBOLS: usize = 50;
/// Key symbols come from this many chunks at most.
const MAX_SCANNED_CHUNKS: usize = 200;

// Import targets, best effort across languages.
static_regex!(
    IMPORT,
    concat!(
        r"(?m)^\s*(?:from\s+([\w./-]+)\s+import|import\s+([\w./-]+)",
        r#"|#include\s+["<]([\w./-]+)[">]"#,
        r#"|(?:import|require|use)\s*\(?\s*['"]([\w./-]+)['"])"#
    )
);

impl App {
    pub async fn search_code(
        &self,
        repository_id: Uuid,
        query: &str,
        limit: i64,
    ) -> AppResult<Vec<CodeMatch>> {
        self.with_source_code(repository_id).await?;
        let scope = SearchScope::Repositories(&[repository_id]);
        Ok(self.ports.embeddings.search_code(scope, query, limit).await?)
    }

    /// Named symbols, optionally only those called `name`.
    pub async fn symbols(&self, repository_id: Uuid, name: Option<&str>) -> AppResult<Vec<Symbol>> {
        self.with_source_code(repository_id).await?;
        let name = name.filter(|n| !n.is_empty());
        let mut symbols = self.ports.source_chunks.list_symbols(repository_id, name).await?;
        symbols.retain(|s| s.symbol_name.is_some());
        Ok(symbols)
    }

    pub async fn file_content(
        &self,
        repository_id: Uuid,
        file_id: Uuid,
        caller: Option<&CallerIdentity>,
    ) -> AppResult<Value> {
        self.with_source_code(repository_id).await?;
        let file = self.file_of(repository_id, file_id).await?;
        let Some(content) = file.content.as_ref().filter(|_| file.content_captured) else {
            let reason = if file.quarantined {
                "quarantined (contained a secret)"
            } else {
                "not captured (ignored, binary, or over the size cap)"
            };
            return Err(AppError::ContentUnavailable(format!(
                "content for {} is unavailable: {reason}",
                file.path
            )));
        };
        self.record_audit(caller, "code.file_content", Some(&file.path)).await?;
        Ok(json!({
            "path": file.path,
            "language": file.language,
            "size_bytes": file.size_bytes,
            "content": content,
        }))
    }

    /// Files this one imports and files that import it, matched by file name.
    pub async fn related_files(&self, repository_id: Uuid, file_id: Uuid) -> AppResult<Value> {
        self.with_source_code(repository_id).await?;
        let target = self.file_of(repository_id, file_id).await?;
        let files = self.ports.files.list_with_content(repository_id).await?;
        let by_stem: HashMap<String, &str> =
            files.iter().map(|f| (stem(&f.path), f.path.as_str())).collect();

        let imports: BTreeSet<&str> = imported_stems(target.content.as_deref())
            .iter()
            .filter_map(|name| by_stem.get(name).copied())
            .filter(|path| *path != target.path)
            .collect();
        let target_stem = stem(&target.path);
        let imported_by: BTreeSet<&str> = files
            .iter()
            .filter(|f| f.path != target.path)
            .filter(|f| imported_stems(f.content.as_deref()).contains(&target_stem))
            .map(|f| f.path.as_str())
            .collect();
        Ok(json!({ "path": target.path, "imports": imports, "imported_by": imported_by }))
    }

    pub async fn explain_structure(&self, repository_id: Uuid) -> AppResult<Value> {
        let repository = self.synced(repository_id).await?;
        let files = self.ports.files.list_without_content(repository_id).await?;
        let mut languages: IndexMap<&str, i64> = IndexMap::new();
        for language in files.iter().filter_map(|f| f.language.as_deref()) {
            *languages.entry(language).or_default() += 1;
        }
        languages.sort_by(|_, a, _, b| b.cmp(a));
        let important: Vec<Value> = files
            .iter()
            .filter(|f| f.is_important)
            .take(MAX_IMPORTANT_FILES)
            .map(|f| json!({ "path": f.path, "kind": f.important_kind }))
            .collect();
        Ok(json!({
            "full_name": repository.full_name,
            "primary_language": repository.primary_language,
            "file_count": files.len(),
            "languages": languages,
            "important_files": important,
            "key_symbols": self.key_symbols(&repository).await?,
        }))
    }

    async fn key_symbols(&self, repository: &Repository) -> AppResult<Vec<Value>> {
        if !repository.indexing_mode.includes_source_code() {
            return Ok(Vec::new());
        }
        let symbols = self.ports.source_chunks.list_symbols(repository.id, None).await?;
        Ok(symbols
            .iter()
            .take(MAX_SCANNED_CHUNKS)
            .filter(|s| s.symbol_name.is_some())
            .take(MAX_KEY_SYMBOLS)
            .map(|s| json!({ "symbol_name": s.symbol_name, "chunk_type": s.chunk_type }))
            .collect())
    }

    /// A repository that has completed at least one sync.
    async fn synced(&self, id: Uuid) -> AppResult<Repository> {
        let repository = self.repository(id).await?;
        if repository.is_synced() {
            return Ok(repository);
        }
        Err(AppError::NotSynced(format!(
            "repository {} has not completed a sync",
            repository.full_name
        )))
    }

    async fn with_source_code(&self, id: Uuid) -> AppResult<Repository> {
        let repository = self.synced(id).await?;
        if repository.indexing_mode.includes_source_code() {
            return Ok(repository);
        }
        Err(AppError::SourceNotIndexed(format!(
            "repository {} is indexed as '{}', which does not capture source code",
            repository.full_name, repository.indexing_mode
        )))
    }

    async fn file_of(&self, repository_id: Uuid, file_id: Uuid) -> AppResult<SourceFile> {
        let file = self.ports.files.get(file_id).await?;
        file.filter(|f| f.repository_id == repository_id)
            .ok_or_else(|| AppError::UnknownResource(format!("file {file_id} not found")))
    }
}

/// Lower-case file name up to its first dot.
fn stem(path: &str) -> String {
    basename(path).split('.').next().unwrap_or_default().to_lowercase()
}

fn imported_stems(content: Option<&str>) -> BTreeSet<String> {
    IMPORT
        .captures_iter(content.unwrap_or_default())
        .filter_map(|found| found.iter().skip(1).flatten().next())
        .map(|target| {
            let name = basename(target.as_str());
            stem(name.rsplit('.').next().unwrap_or(name))
        })
        .collect()
}
