use indexmap::IndexMap;
use indexmap::map::Entry;
use serde::Serialize;
use uuid::Uuid;

use super::App;
use super::metrics::integer;
use crate::domain::entities::{
    ContextPack, ContextPackContent, DocRef, FileRef, OpenSpecRef, Repository, SourceChunkRef,
    WorkItemRef, now,
};
use crate::domain::enums::IndexingMode;
use crate::domain::relevance::keyword_score;
use crate::domain::text::round_to;
use crate::error::{AppError, AppResult};
use crate::ports::{DocumentMatch, SearchScope, WorkItemFilter};

const MIN_SCORE: f64 = 0.15;
const TOP_N: usize = 8;
const IMPORTANT_FILE_BONUS: f64 = 0.1;

/// The question behind a repository's generated feature catalogue.
pub const FEATURE_DOCUMENT_PROMPT: &str = "Write a Markdown document titled '# Features' that \
    catalogs this project's capabilities and features, grouped into logical sections, each with \
    a one-line description. Base it strictly on the provided context (documentation, OpenSpec \
    specs, code); do not invent features. If the context is thin, list only what is supported \
    and say so.";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Answer {
    pub answer: String,
    pub sources: Vec<Citation>,
    /// False when the indexed content does not cover the question.
    pub grounded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Citation {
    pub path: String,
    pub title: String,
    pub score: f64,
}

impl App {
    pub async fn search_documents(
        &self,
        repository_id: Uuid,
        query: &str,
        limit: i64,
    ) -> AppResult<Vec<DocumentMatch>> {
        self.ever_synced(repository_id).await?;
        self.matching_documents(repository_id, query, limit).await
    }

    /// Everything indexed that is relevant to a task, reusing the pack of the same sync.
    pub async fn context_pack(&self, repository_id: Uuid, query: &str) -> AppResult<ContextPack> {
        let repository = self.ever_synced(repository_id).await?;
        let mode = repository.indexing_mode;
        let synced_at = repository.last_synced_at;
        let packs = &self.ports.context_packs;
        if let Some(pack) = packs.find_cached(repository_id, query, mode, synced_at).await? {
            return Ok(pack);
        }
        let relevant_docs = self.relevant_documents(repository_id, query).await?;
        let relevant_openspec_changes = self.relevant_changes(repository_id, query).await?;
        let excluded_categories = excluded_categories(mode);
        let pack = ContextPack {
            id: Uuid::new_v4(),
            repository_id,
            query: query.to_owned(),
            mode,
            content: ContextPackContent {
                repository_summary: self.repository_summary(&repository).await?,
                relevant_issues: self.relevant_issues(&repository, query).await?,
                relevant_pull_requests: self.relevant_pull_requests(&repository, query).await?,
                relevant_files: self.relevant_files(&repository, query).await?,
                source_chunks: self.relevant_source(&repository, query).await?,
                risks: risks(&relevant_docs, &relevant_openspec_changes, &excluded_categories),
                suggested_next_steps: next_steps(&relevant_docs, &relevant_openspec_changes),
                relevant_docs,
                relevant_openspec_changes,
                excluded_categories,
            },
            sync_timestamp: synced_at,
            created_at: Some(now()),
        };
        packs.save(&pack).await?;
        Ok(pack)
    }

    /// Answer from indexed documents with citations, or say that they do not cover it.
    pub async fn ask(&self, repository_id: Uuid, question: &str) -> AppResult<Answer> {
        let repository = self.ever_synced(repository_id).await?;
        let mut matches = self.matching_documents(repository_id, question, TOP_N as i64).await?;
        matches.retain(|m| m.score >= MIN_SCORE);
        if matches.is_empty() {
            return Ok(Answer {
                answer: format!(
                    "The indexed context does not cover this question. Indexed content types \
                     for this repository: {}.",
                    indexed_content(repository.indexing_mode).join(", ")
                ),
                sources: Vec::new(),
                grounded: false,
            });
        }
        let context: Vec<String> =
            matches.iter().map(|m| format!("[{}] {}", m.path, m.excerpt)).collect();
        let answer = self.ports.answerer.answer(question, &context).await?;
        Ok(Answer { answer, sources: citations(matches), grounded: true })
    }

    async fn ever_synced(&self, id: Uuid) -> AppResult<Repository> {
        let repository = self.repository(id).await?;
        if repository.is_synced() {
            return Ok(repository);
        }
        Err(AppError::NotSynced(format!(
            "repository {} has never completed a sync",
            repository.full_name
        )))
    }

    async fn matching_documents(
        &self,
        repository_id: Uuid,
        query: &str,
        limit: i64,
    ) -> AppResult<Vec<DocumentMatch>> {
        let scope = SearchScope::Repositories(&[repository_id]);
        Ok(self.ports.embeddings.search_documents(scope, query, limit).await?)
    }

    async fn relevant_documents(&self, id: Uuid, query: &str) -> AppResult<Vec<DocRef>> {
        let mut by_path: IndexMap<String, DocRef> = IndexMap::new();
        for m in self.matching_documents(id, query, TOP_N as i64).await? {
            by_path.entry(m.path.clone()).or_insert(DocRef {
                path: m.path,
                title: m.title,
                doc_type: m.doc_type,
                score: round_to(m.score, 4),
                excerpt: Some(m.excerpt),
            });
        }
        Ok(by_path.into_values().collect())
    }

    async fn relevant_changes(&self, id: Uuid, query: &str) -> AppResult<Vec<OpenSpecRef>> {
        let changes = self.ports.openspec.list_by_repository(id).await?;
        let scored = changes.into_iter().map(|c| {
            let name = c.change_id.replace('-', " ");
            let fields = [
                (Some(name.as_str()), 2.0),
                (c.proposal.as_deref(), 1.0),
                (c.tasks.as_deref(), 0.5),
            ];
            OpenSpecRef {
                score: round_to(keyword_score(query, &fields), 4),
                status: c.status.to_string(),
                change_id: c.change_id,
                path: c.path,
            }
        });
        Ok(top(scored, |r| r.score))
    }

    async fn relevant_issues(
        &self,
        repository: &Repository,
        query: &str,
    ) -> AppResult<Vec<WorkItemRef>> {
        if !repository.indexing_mode.includes_issues_and_prs() {
            return Ok(Vec::new());
        }
        let issues = self.ports.issues.list(repository.id, WorkItemFilter::default()).await?;
        let scored = issues.into_iter().map(|i| {
            let labels = i.labels.join(" ");
            let fields = [
                (Some(i.title.as_str()), 2.0),
                (i.body.as_deref(), 1.0),
                (Some(labels.as_str()), 1.0),
            ];
            WorkItemRef {
                score: round_to(keyword_score(query, &fields), 4),
                number: i.number,
                state: i.state.to_string(),
                title: i.title,
            }
        });
        Ok(top(scored, |r| r.score))
    }

    async fn relevant_pull_requests(
        &self,
        repository: &Repository,
        query: &str,
    ) -> AppResult<Vec<WorkItemRef>> {
        if !repository.indexing_mode.includes_issues_and_prs() {
            return Ok(Vec::new());
        }
        let prs = self.ports.pull_requests.list(repository.id, WorkItemFilter::default()).await?;
        let scored = prs.into_iter().map(|p| {
            let fields = [(Some(p.title.as_str()), 2.0), (p.body.as_deref(), 1.0)];
            WorkItemRef {
                score: round_to(keyword_score(query, &fields), 4),
                number: p.number,
                state: p.state.to_string(),
                title: p.title,
            }
        });
        Ok(top(scored, |r| r.score))
    }

    async fn relevant_files(
        &self,
        repository: &Repository,
        query: &str,
    ) -> AppResult<Vec<FileRef>> {
        if !repository.indexing_mode.includes_file_tree() {
            return Ok(Vec::new());
        }
        let files = self.ports.files.list_without_content(repository.id).await?;
        let scored = files.into_iter().filter(|f| !f.is_binary).map(|f| {
            let words = f.path.replace(['/', '_'], " ");
            let bonus = if f.is_important { IMPORTANT_FILE_BONUS } else { 0.0 };
            FileRef {
                score: round_to(keyword_score(query, &[(Some(&words), 1.0)]) + bonus, 4),
                path: f.path,
                kind: f.important_kind,
            }
        });
        Ok(top(scored, |r| r.score))
    }

    async fn relevant_source(
        &self,
        repository: &Repository,
        query: &str,
    ) -> AppResult<Vec<SourceChunkRef>> {
        if !repository.indexing_mode.includes_source_code() {
            return Ok(Vec::new());
        }
        let scope = SearchScope::Repositories(&[repository.id]);
        let matches = self.ports.embeddings.search_code(scope, query, TOP_N as i64).await?;
        Ok(matches
            .into_iter()
            .filter(|m| m.score >= MIN_SCORE)
            .map(|m| SourceChunkRef {
                path: m.path,
                symbol_name: m.symbol_name,
                chunk_type: m.chunk_type,
                start_line: m.start_line,
                end_line: m.end_line,
                score: round_to(m.score, 4),
                excerpt: Some(m.excerpt),
            })
            .collect())
    }

    async fn repository_summary(&self, repository: &Repository) -> AppResult<String> {
        let or = |text: &Option<String>, default: &str| {
            text.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| default.to_owned())
        };
        let mut summary = format!(
            "{}: {}. Primary language: {}. Indexing mode: {}.",
            repository.full_name,
            or(&repository.description, "no description"),
            or(&repository.primary_language, "unknown"),
            repository.indexing_mode
        );
        if let Some(stored) = self.ports.metrics.get(repository.id).await? {
            let s = &stored.summary;
            // `True`/`False`/`None` is the established text of this summary.
            let has_readme = match s["has_readme"].as_bool() {
                Some(true) => "True",
                Some(false) => "False",
                None => "None",
            };
            summary.push_str(&format!(
                " Docs: {} (README: {has_readme}, OpenSpec changes: {}). Issues open/closed: \
                 {}/{}. PRs open/merged: {}/{}.",
                integer(s, "documents"),
                integer(s, "openspec_changes"),
                integer(s, "open_issues"),
                integer(s, "closed_issues"),
                integer(s, "open_prs"),
                integer(s, "merged_prs"),
            ));
        }
        Ok(summary)
    }
}

/// The best results, highest score first.
fn top<T>(items: impl Iterator<Item = T>, score: impl Fn(&T) -> f64) -> Vec<T> {
    let mut items: Vec<T> = items.filter(|item| score(item) >= MIN_SCORE).collect();
    items.sort_by(|a, b| score(b).total_cmp(&score(a)));
    items.truncate(TOP_N);
    items
}

/// One citation per document, with its best score, in order of first appearance.
fn citations(matches: Vec<DocumentMatch>) -> Vec<Citation> {
    let mut best: IndexMap<String, DocumentMatch> = IndexMap::new();
    for m in matches {
        match best.entry(m.path.clone()) {
            Entry::Occupied(mut current) if m.score > current.get().score => {
                current.insert(m);
            }
            Entry::Occupied(_) => {}
            Entry::Vacant(slot) => {
                slot.insert(m);
            }
        }
    }
    best.into_values()
        .map(|m| Citation { path: m.path, title: m.title, score: round_to(m.score, 4) })
        .collect()
}

fn indexed_content(mode: IndexingMode) -> Vec<&'static str> {
    let mut types = vec!["documentation", "openspec"];
    if mode.includes_issues_and_prs() {
        types.extend(["issues", "pull_requests"]);
    }
    if mode.includes_file_tree() {
        types.push("file_tree");
    }
    types
}

fn excluded_categories(mode: IndexingMode) -> Vec<String> {
    [
        ("issues", mode.includes_issues_and_prs()),
        ("pull_requests", mode.includes_issues_and_prs()),
        ("files", mode.includes_file_tree()),
        ("source_code", mode.includes_source_code()),
    ]
    .into_iter()
    .filter(|(_, included)| !included)
    .map(|(category, _)| category.to_owned())
    .collect()
}

fn risks(docs: &[DocRef], changes: &[OpenSpecRef], excluded: &[String]) -> Vec<String> {
    let mut risks = Vec::new();
    if docs.is_empty() {
        risks.push("No relevant documentation found for this task.".to_owned());
    }
    let active: Vec<&str> = changes
        .iter()
        .filter(|c| c.status == "active")
        .map(|c| c.change_id.as_str())
        .take(3)
        .collect();
    if !active.is_empty() {
        risks.push(format!(
            "Active OpenSpec changes may overlap with this task: {}",
            active.join(", ")
        ));
    }
    if !excluded.is_empty() {
        let mut excluded = excluded.to_vec();
        excluded.sort();
        risks.push(format!("Content not indexed in this mode: {}", excluded.join(", ")));
    }
    risks
}

fn next_steps(docs: &[DocRef], changes: &[OpenSpecRef]) -> Vec<String> {
    let mut steps = Vec::new();
    if let Some(doc) = docs.first() {
        steps.push(format!("Read {} first.", doc.path));
    }
    if let Some(change) = changes.first() {
        steps.push(format!("Review OpenSpec change '{}'.", change.change_id));
    }
    steps.push("Request full content of the referenced items before implementing.".to_owned());
    steps
}
