use std::collections::HashSet;

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Value, json};

use super::App;
use super::metrics::{bug_count, integer};
use crate::domain::entities::{ReadinessSnapshot, Repository, gate_rank, now};
use crate::domain::enums::{DocumentType, IndexingMode};
use crate::domain::full_name::RepositoryFullName;
use crate::domain::readiness::{Readiness, ReadinessInputs, classify};
use crate::domain::signals;
use crate::error::AppResult;

const HISTORY_LIMIT: usize = 180;

#[derive(Serialize)]
struct RepositoryReadiness<'a> {
    full_name: &'a RepositoryFullName,
    indexing_mode: IndexingMode,
    #[serde(flatten)]
    readiness: Readiness,
}

impl App {
    pub async fn repository_readiness(&self, full_name: &str) -> AppResult<Value> {
        let repository = self.indexed_by_name(full_name).await?;
        let report = RepositoryReadiness {
            full_name: &repository.full_name,
            indexing_mode: repository.indexing_mode,
            readiness: self.readiness_of(&repository).await?,
        };
        Ok(serde_json::to_value(report).map_err(anyhow::Error::from)?)
    }

    /// Gates of an organization's repositories, most ready first.
    pub async fn organization_readiness(&self, organization: &str) -> AppResult<Value> {
        let mut distribution = IndexMap::from([("MVP", 0), ("READY", 0), ("DONE", 0)]);
        let mut rows = Vec::new();
        for repository in self.enabled_repositories(Some(organization)).await? {
            let readiness = self.readiness_of(&repository).await?;
            *distribution.entry(readiness.gate).or_default() += 1;
            rows.push((readiness, repository));
        }
        rows.sort_by(|(a, x), (b, y)| {
            gate_rank(b.gate)
                .cmp(&gate_rank(a.gate))
                .then_with(|| x.full_name.as_str().cmp(y.full_name.as_str()))
        });
        let repositories: Vec<Value> = rows
            .iter()
            .map(|(readiness, repository)| {
                json!({
                    "repository_id": repository.id,
                    "full_name": repository.full_name,
                    "gate": readiness.gate,
                    "missing_for_ready": readiness.missing_for_ready,
                    "missing_for_done": readiness.missing_for_done,
                })
            })
            .collect();
        Ok(json!({
            "organization": organization,
            "total": repositories.len(),
            "distribution": distribution,
            "repositories": repositories,
        }))
    }

    /// Record today's gate of every enabled repository; returns how many.
    pub async fn record_readiness(&self) -> AppResult<usize> {
        let repositories = self.enabled_repositories(None).await?;
        let captured_at = now();
        for repository in &repositories {
            let snapshot = ReadinessSnapshot {
                repository_id: repository.id,
                captured_on: captured_at.date_naive(),
                captured_at,
                gate: self.readiness_of(repository).await?.gate.to_owned(),
            };
            self.ports.readiness_history.record(&snapshot).await?;
        }
        Ok(repositories.len())
    }

    pub async fn readiness_history(&self, full_name: &str) -> AppResult<Value> {
        let repository = self.indexed_by_name(full_name).await?;
        let snapshots = self.ports.readiness_history.list_by_repository(repository.id).await?;
        let history: Vec<Value> = snapshots
            .iter()
            .take(HISTORY_LIMIT)
            .map(|s| json!({ "date": s.captured_on, "gate": s.gate }))
            .collect();
        Ok(json!({ "full_name": repository.full_name, "history": history }))
    }

    pub async fn organization_regressions(&self, organization: &str) -> AppResult<Value> {
        let regressions = self.readiness_regressions(organization).await?;
        Ok(json!({ "organization": organization, "regressions": regressions }))
    }

    /// Repositories whose gate dropped between the last two snapshots, by name.
    pub(super) async fn readiness_regressions(&self, organization: &str) -> AppResult<Vec<Value>> {
        let mut repositories = self.enabled_repositories(Some(organization)).await?;
        repositories.sort_by(|a, b| a.full_name.as_str().cmp(b.full_name.as_str()));
        let history = self.ports.readiness_history.list_all().await?;
        let rank = |s: &ReadinessSnapshot| gate_rank(&s.gate).unwrap_or(0);
        Ok(repositories
            .iter()
            .filter_map(|repository| {
                let [.., previous, current] = history.get(&repository.id)?.as_slice() else {
                    return None;
                };
                (rank(current) < rank(previous)).then(|| {
                    json!({
                        "repository_id": repository.id,
                        "full_name": repository.full_name,
                        "from_gate": previous.gate,
                        "to_gate": current.gate,
                        "date": current.captured_on,
                    })
                })
            })
            .collect())
    }

    async fn readiness_of(&self, repository: &Repository) -> AppResult<Readiness> {
        let id = repository.id;
        let files = self.ports.files.list_without_content(id).await?;
        let signals =
            signals::detect(files.iter().map(|f| f.path.as_str()), repository.indexing_mode);
        let documents = self.ports.documents.list_without_content(id).await?;
        let kinds: HashSet<DocumentType> = documents.iter().map(|d| d.kind).collect();
        let has = |kind| Some(kinds.contains(&kind));
        let has_changes = !self.ports.openspec.list_by_repository(id).await?.is_empty();
        let (issues, prs, summary) = self
            .ports
            .metrics
            .get(id)
            .await?
            .map(|m| (m.issue_metrics, m.pr_metrics, m.summary))
            .unwrap_or_default();
        Ok(classify(&ReadinessInputs {
            has_readme: has(DocumentType::Readme),
            has_guide_doc: has(DocumentType::Docs),
            has_adr: has(DocumentType::Architecture),
            has_security_doc: has(DocumentType::Security),
            has_openspec: Some(has_changes || kinds.contains(&DocumentType::OpenSpec)),
            has_ci: signals.has_ci,
            has_tests: signals.has_tests,
            has_dependency_manifest: signals.has_dependency_manifest,
            has_dependabot: signals.has_dependabot,
            has_security_scanning: signals.has_security_scanning,
            has_releases: summary["has_releases"].as_bool(),
            open_critical_vulns: summary["vulnerabilities"]["critical"].as_i64(),
            closed_issues: integer(&issues, "closed_count"),
            merged_prs: integer(&prs, "merged_count"),
            open_issues: integer(&issues, "open_count"),
            open_bugs: bug_count(&issues),
        }))
    }
}
