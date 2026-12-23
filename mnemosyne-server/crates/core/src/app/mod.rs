//! Use cases, grouped by topic. All are methods of [`App`].

mod api_keys;
mod audit;
mod capabilities;
mod code;
mod connections;
mod context;
mod cross_repo;
mod daily;
mod delivery;
mod digest;
mod incremental_sync;
mod intelligence;
mod memory;
mod metrics;
mod organization;
mod readiness;
mod repositories;
mod sync;
mod webhooks;

pub use api_keys::{CreatedApiKey, NewApiKey};
pub use connections::{AppManifest, ConnectionHealth, ConnectionView};
pub use context::{Answer, Citation, FEATURE_DOCUMENT_PROMPT};
pub use cross_repo::SearchKind;
pub use daily::{DailySummary, DiscoverySummary, EnqueueSummary};
pub use delivery::{
    BacklogForecast, FlowMetrics, MilestoneProgress, QualitySignals, ScorecardEntry, TeamLoad,
    ThroughputTrend, TrendPoint, WorkMix,
};
pub use intelligence::{
    BacklogMetrics, DeliveryMetrics, MaintenanceRisk, PortfolioEntry, PortfolioOverview,
    ReviewBottlenecks,
};
pub use memory::{MemoryOwner, NewMemory};
pub use repositories::Selection;

use uuid::Uuid;

use crate::domain::entities::Repository;
use crate::domain::enums::IndexingMode;
use crate::error::{AppError, AppResult};
use crate::ports::Ports;

#[derive(Debug, Clone)]
pub struct AppSettings {
    pub public_api_base_url: String,
    pub github_web_base_url: String,
    /// Signs the state of the GitHub App onboarding.
    pub state_secret: String,
    pub source_size_cap_bytes: i64,
    pub code_window_lines: usize,
    pub code_window_overlap: usize,
    pub default_org_sync_enabled: bool,
    pub scheduled_discovery_enabled: bool,
    pub scheduled_sync_stagger_seconds: f64,
    /// 0 = no limit.
    pub scheduled_sync_max_repos_per_run: usize,
    pub auto_enable_new_repos: bool,
    pub auto_enable_mode: IndexingMode,
    pub auto_enable_archived: bool,
    pub alert_digest_enabled: bool,
    /// 0 = keep everything.
    pub history_retention_days: i64,
}

#[derive(Clone)]
pub struct App {
    pub ports: Ports,
    pub settings: AppSettings,
}

impl App {
    pub fn new(ports: Ports, settings: AppSettings) -> Self {
        Self { ports, settings }
    }

    /// A repository that is enabled, by id. A disabled one is no longer indexed.
    async fn indexed(&self, id: Uuid) -> AppResult<Repository> {
        let repository = self.ports.repositories.get(id).await?;
        repository
            .filter(|r| r.enabled)
            .ok_or_else(|| AppError::UnknownResource(format!("repository {id} is not indexed")))
    }

    /// A repository that is enabled, by full name.
    async fn indexed_by_name(&self, full_name: &str) -> AppResult<Repository> {
        let repository = self.ports.repositories.get_by_full_name(full_name).await?;
        repository.filter(|r| r.enabled).ok_or_else(|| AppError::repository_not_indexed(full_name))
    }

    /// Enabled repositories, optionally of one organization.
    async fn enabled_repositories(&self, organization: Option<&str>) -> AppResult<Vec<Repository>> {
        let mut repositories = self.ports.repositories.list_all(true).await?;
        retain_organization(&mut repositories, organization);
        Ok(repositories)
    }
}

fn retain_organization(repositories: &mut Vec<Repository>, organization: Option<&str>) {
    if let Some(organization) = organization {
        let login = organization.to_lowercase();
        repositories.retain(|r| r.full_name.owner().to_lowercase() == login);
    }
}
