use std::collections::{BTreeSet, HashMap, HashSet};

use uuid::Uuid;

use super::daily::EnqueueSummary;
use super::{App, retain_organization};
use crate::domain::entities::{Repository, SyncJob};
use crate::domain::enums::{ConnectionKind, IndexingMode, SyncStatus};
use crate::domain::full_name::RepositoryFullName;
use crate::error::{AppError, AppResult};
use crate::ports::{Job, RepositoryData};

/// Whether to index a repository, and how. `mode: None` keeps the current mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub enabled: bool,
    pub mode: Option<IndexingMode>,
}

impl Selection {
    fn apply(self, repository: &mut Repository) {
        if self.enabled {
            repository.enable(self.mode.unwrap_or(repository.indexing_mode));
        } else {
            repository.enabled = false;
        }
    }
}

impl App {
    /// A repository in the current scope, enabled or not.
    pub async fn repository(&self, id: Uuid) -> AppResult<Repository> {
        let repository = self.ports.repositories.get(id).await?;
        repository.ok_or_else(|| AppError::UnknownResource(format!("repository {id} not found")))
    }

    pub async fn list_repositories(
        &self,
        enabled_only: bool,
        organization: Option<&str>,
    ) -> AppResult<Vec<Repository>> {
        let mut repositories = self.ports.repositories.list_all(enabled_only).await?;
        retain_organization(&mut repositories, organization);
        Ok(repositories)
    }

    /// Store the repositories a connection can read, keeping earlier selections.
    pub async fn discover(&self, connection_id: Uuid) -> AppResult<Vec<Repository>> {
        let connection = self.connection(connection_id).await?;
        let token = self.token_for(&connection).await?;
        // Installation tokens cannot use the endpoint for user tokens.
        let discovered = match connection.kind {
            ConnectionKind::GitHubApp => {
                self.ports.github.list_installation_repositories(&token).await?
            }
            ConnectionKind::Pat => self.ports.github.list_repositories(&token).await?,
        };
        let stored = self.ports.repositories.list_all(false).await?;
        let known: HashMap<i64, &Repository> = stored.iter().map(|r| (r.github_id, r)).collect();
        let repositories = discovered
            .into_iter()
            .map(|data| {
                let prior = known.get(&data.github_id).copied();
                discovered_repository(connection_id, data, prior)
            })
            .collect::<AppResult<Vec<_>>>()?;
        self.ports.repositories.save_many(&repositories).await?;

        let owners: BTreeSet<String> =
            repositories.iter().map(|r| r.full_name.owner().to_owned()).collect();
        let owners: Vec<String> = owners.into_iter().collect();
        let sync_enabled = self.settings.default_org_sync_enabled;
        self.ports.organizations.add_missing(&owners, sync_enabled).await?;
        Ok(self.ports.repositories.list_all(false).await?)
    }

    pub async fn select_repository(&self, id: Uuid, selection: Selection) -> AppResult<Repository> {
        let mut repository = self.repository(id).await?;
        selection.apply(&mut repository);
        self.ports.repositories.save(&repository).await?;
        Ok(repository)
    }

    /// Select the given repositories, ignoring unknown ids; returns how many changed.
    pub async fn select_repositories(
        &self,
        ids: &[Uuid],
        selection: Selection,
    ) -> AppResult<usize> {
        let wanted: HashSet<&Uuid> = ids.iter().collect();
        let mut repositories = self.ports.repositories.list_all(false).await?;
        repositories.retain(|r| wanted.contains(&r.id));
        self.save_selection(repositories, selection).await
    }

    /// Select every repository of an organization; returns how many changed.
    pub async fn select_organization(
        &self,
        organization: &str,
        selection: Selection,
    ) -> AppResult<usize> {
        let repositories = self.list_repositories(false, Some(organization)).await?;
        self.save_selection(repositories, selection).await
    }

    async fn save_selection(
        &self,
        mut repositories: Vec<Repository>,
        selection: Selection,
    ) -> AppResult<usize> {
        repositories.iter_mut().for_each(|r| selection.apply(r));
        self.ports.repositories.save_many(&repositories).await?;
        Ok(repositories.len())
    }

    /// Queue a sync unless one is waiting or running.
    pub async fn trigger_sync(
        &self,
        id: Uuid,
        triggered_by: &str,
        delay_seconds: f64,
    ) -> AppResult<SyncJob> {
        let repository = self.repository(id).await?;
        if !repository.enabled {
            return Err(AppError::UnknownResource(format!(
                "repository {} is not enabled for indexing",
                repository.full_name
            )));
        }
        let latest = self.ports.sync_jobs.get_latest(id).await?;
        let is_active = latest
            .is_some_and(|job| matches!(job.status, SyncStatus::Pending | SyncStatus::Running));
        if is_active || self.ports.sync_lock.is_locked(id).await? {
            return Err(AppError::SyncAlreadyRunning(repository.full_name.to_string()));
        }
        let mut job = SyncJob::new(id, repository.indexing_mode, Some(triggered_by.to_owned()));
        job.plan();
        self.ports.sync_jobs.save(&job).await?;
        let queued = Job::SyncRepository { repository_id: id, job_id: job.id };
        self.ports.queue.enqueue(&queued, delay_seconds).await?;
        Ok(job)
    }

    /// Queue a sync of every enabled repository, spread over time.
    pub async fn sync_all(
        &self,
        triggered_by: &str,
        organization: Option<&str>,
        stagger_seconds: f64,
    ) -> AppResult<EnqueueSummary> {
        let mut repositories = self.enabled_repositories(organization).await?;
        least_recently_synced_first(&mut repositories);
        let mut summary = EnqueueSummary::default();
        for repository in repositories {
            let delay = summary.enqueued as f64 * stagger_seconds;
            match self.trigger_sync(repository.id, triggered_by, delay).await {
                Ok(_) => summary.enqueued += 1,
                Err(error) if error.is_refusal() => summary.skipped += 1,
                Err(error) => return Err(error),
            }
        }
        Ok(summary)
    }

    pub async fn sync_status(&self, id: Uuid) -> AppResult<Option<SyncJob>> {
        self.repository(id).await?;
        Ok(self.ports.sync_jobs.get_latest(id).await?)
    }
}

/// Never-synced repositories first, then the oldest. A repository whose sync failed keeps
/// its old date, so it moves to the front of the next run.
pub(super) fn least_recently_synced_first(repositories: &mut [Repository]) {
    repositories.sort_by_key(|r| r.last_synced_at);
}

fn discovered_repository(
    connection_id: Uuid,
    data: RepositoryData,
    prior: Option<&Repository>,
) -> AppResult<Repository> {
    let full_name = RepositoryFullName::try_from(data.full_name).map_err(anyhow::Error::from)?;
    Ok(Repository {
        id: prior.map_or_else(Uuid::new_v4, |r| r.id),
        connection_id,
        github_id: data.github_id,
        full_name,
        description: data.description,
        visibility: data.visibility,
        default_branch: data.default_branch,
        primary_language: data.primary_language,
        archived: data.archived,
        github_updated_at: data.updated_at,
        enabled: prior.is_some_and(|r| r.enabled),
        indexing_mode: prior.map_or(IndexingMode::DocsOnly, |r| r.indexing_mode),
        last_synced_at: prior.and_then(|r| r.last_synced_at),
    })
}
