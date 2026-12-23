//! The daily run: discovery, a full sync, snapshots, alerts and retention.

use std::collections::HashSet;

use serde::Serialize;
use uuid::Uuid;

use super::repositories::least_recently_synced_first;
use super::{App, Selection};
use crate::domain::entities::{Repository, SyncRun, now};

use crate::error::AppResult;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiscoverySummary {
    pub discovered: usize,
    pub newly_enabled: usize,
    pub skipped_archived: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct EnqueueSummary {
    pub enqueued: usize,
    pub skipped: usize,
    #[serde(skip)]
    pub failed: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DailySummary {
    pub discovery: DiscoverySummary,
    pub sync: EnqueueSummary,
}

impl App {
    /// Must run without an organization restriction.
    pub async fn run_daily(&self) -> AppResult<DailySummary> {
        let started_at = now();
        let discovery = if self.settings.scheduled_discovery_enabled {
            self.scheduled_discovery().await?
        } else {
            DiscoverySummary::default()
        };
        let sync = self.scheduled_sync().await?;
        // The remaining steps are independent: one failing must not stop the others.
        log_failure("readiness snapshots", self.record_readiness().await);
        log_failure("digest delivery", self.deliver_digests().await);
        log_failure("history pruning", self.prune_history().await);
        let run = SyncRun {
            id: Uuid::new_v4(),
            trigger: "scheduler".to_owned(),
            started_at,
            finished_at: now(),
            discovered: discovery.discovered as i64,
            newly_enabled: discovery.newly_enabled as i64,
            skipped_archived: discovery.skipped_archived as i64,
            enqueued: sync.enqueued as i64,
            skipped: sync.skipped as i64,
            failed: sync.failed as i64,
        };
        self.ports.sync_runs.record(&run).await?;
        let summary = DailySummary { discovery, sync };
        tracing::info!(?summary, "daily run finished");
        Ok(summary)
    }

    /// Discover on every connection, then enable repositories seen for the first time.
    ///
    /// A repository known before is never enabled, so a manual choice is kept.
    pub async fn scheduled_discovery(&self) -> AppResult<DiscoverySummary> {
        let known: HashSet<i64> =
            self.ports.repositories.list_all(false).await?.iter().map(|r| r.github_id).collect();
        for connection in self.ports.connections.list_all().await? {
            if let Err(error) = self.discover(connection.id).await {
                tracing::error!(%error, connection = %connection.id, "scheduled discovery failed");
            }
        }
        let repositories = self.ports.repositories.list_all(false).await?;
        let mut summary =
            DiscoverySummary { discovered: repositories.len(), ..DiscoverySummary::default() };
        if self.settings.auto_enable_new_repos {
            let new = repositories.iter().filter(|r| !known.contains(&r.github_id));
            self.enable_new(new, &mut summary).await?;
        }
        Ok(summary)
    }

    async fn enable_new(
        &self,
        repositories: impl Iterator<Item = &Repository> + Send,
        summary: &mut DiscoverySummary,
    ) -> AppResult<()> {
        let disabled = self.disabled_organizations().await?;
        let selection = Selection { enabled: true, mode: Some(self.settings.auto_enable_mode) };
        for repository in repositories {
            if repository.archived && !self.settings.auto_enable_archived {
                summary.skipped_archived += 1;
            } else if !disabled.contains(repository.full_name.owner()) {
                self.select_repository(repository.id, selection).await?;
                summary.newly_enabled += 1;
            }
        }
        Ok(())
    }

    /// Queue a sync of enabled repositories, least recently synced first, up to the limit.
    pub async fn scheduled_sync(&self) -> AppResult<EnqueueSummary> {
        let mut repositories = self.enabled_repositories(None).await?;
        let total = repositories.len();
        let disabled = self.disabled_organizations().await?;
        repositories.retain(|r| !disabled.contains(r.full_name.owner()));
        least_recently_synced_first(&mut repositories);
        let mut summary =
            EnqueueSummary { skipped: total - repositories.len(), ..EnqueueSummary::default() };
        let limit = self.settings.scheduled_sync_max_repos_per_run;
        if limit > 0 {
            repositories.truncate(limit);
        }
        for repository in &repositories {
            let delay = summary.enqueued as f64 * self.settings.scheduled_sync_stagger_seconds;
            match self.trigger_sync(repository.id, "scheduler", delay).await {
                Ok(_) => summary.enqueued += 1,
                Err(error) if error.is_refusal() => summary.skipped += 1,
                Err(error) => {
                    tracing::error!(%error, repository = %repository.full_name, "enqueue failed");
                    summary.failed += 1;
                }
            }
        }
        Ok(summary)
    }

    /// Send each organization's digest to the alert webhook, unless there is nothing in it.
    async fn deliver_digests(&self) -> AppResult<()> {
        if !self.settings.alert_digest_enabled || !self.ports.notifier.is_configured() {
            return Ok(());
        }
        for organization in self.ports.organizations.list_all().await? {
            if !organization.sync_enabled {
                continue;
            }
            let digest = self.digest(&organization.login).await?;
            if digest["is_empty"] != true {
                let delivered = self.ports.notifier.send(&digest).await;
                tracing::info!(organization = organization.login, delivered, "digest");
            }
        }
        Ok(())
    }

    async fn prune_history(&self) -> AppResult<()> {
        let days = self.settings.history_retention_days;
        if days > 0 {
            let metrics = self.ports.metrics_history.prune(days).await?;
            let readiness = self.ports.readiness_history.prune(days).await?;
            tracing::info!(metrics, readiness, days, "pruned history");
        }
        Ok(())
    }

    async fn disabled_organizations(&self) -> AppResult<HashSet<String>> {
        let organizations = self.ports.organizations.list_all().await?;
        Ok(organizations.into_iter().filter(|o| !o.sync_enabled).map(|o| o.login).collect())
    }
}

fn log_failure<T>(step: &str, result: AppResult<T>) {
    if let Err(error) = result {
        tracing::error!(%error, step, "daily step failed");
    }
}
