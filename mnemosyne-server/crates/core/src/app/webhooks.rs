use uuid::Uuid;

use super::App;
use crate::domain::entities::{WebhookDelivery, now};
use crate::domain::enums::WebhookIntent;
use crate::domain::org_scope;
use crate::domain::webhooks::{WebhookEvent, route};
use crate::error::{AppError, AppResult};

const PROCESSED: &str = "processed";
const IGNORED: &str = "ignored";

impl App {
    /// Process a delivery whose signature was checked; returns the outcome.
    ///
    /// The signature authenticates GitHub, not a caller, so every organization is visible.
    pub async fn process_webhook(&self, event: &WebhookEvent) -> AppResult<&'static str> {
        org_scope::unrestricted(self.process(event)).await
    }

    async fn process(&self, event: &WebhookEvent) -> AppResult<&'static str> {
        let has_id = !event.delivery_id.is_empty();
        if has_id && self.ports.webhook_deliveries.exists(&event.delivery_id).await? {
            return Ok("duplicate");
        }
        let outcome = if self.dispatch(event).await? { PROCESSED } else { IGNORED };
        if has_id {
            let delivery = WebhookDelivery {
                id: Uuid::new_v4(),
                delivery_id: event.delivery_id.clone(),
                event: event.event.clone(),
                action: event.action.clone(),
                repository_full_name: event.repository_full_name.clone(),
                outcome: outcome.to_owned(),
                received_at: now(),
            };
            self.ports.webhook_deliveries.record(&delivery).await?;
        }
        Ok(outcome)
    }

    async fn dispatch(&self, event: &WebhookEvent) -> AppResult<bool> {
        let Some(full_name) = event.repository_full_name.as_deref() else { return Ok(false) };
        if !self.covers(event, full_name).await? {
            return Ok(false);
        }
        match route(event) {
            WebhookIntent::Ignore => Ok(false),
            WebhookIntent::ReconcileInstallation => {
                self.rediscover(event.installation_id.as_deref()).await
            }
            WebhookIntent::SyncRepository => self.sync_after_push(full_name).await,
            WebhookIntent::SyncIssue => {
                self.sync_issue(full_name, event.issue_number().unwrap_or(0)).await
            }
            WebhookIntent::SyncPullRequest => {
                self.sync_pull_request(full_name, event.pull_request_number().unwrap_or(0)).await
            }
            WebhookIntent::UpdateRepository => self.update_repository(full_name).await,
            WebhookIntent::RemoveRepository => self.remove_repository(full_name).await,
        }
    }

    /// Whether the installation that signed the event has to do with the repository. Those who
    /// manage one installation must not affect the repositories of others.
    async fn covers(&self, event: &WebhookEvent, full_name: &str) -> AppResult<bool> {
        let Some(id) = event.installation_id.as_deref() else { return Ok(false) };
        let Some(connection) = self.installation(id).await? else { return Ok(false) };
        let owner = full_name.split('/').next().unwrap_or_default();
        if owner.eq_ignore_ascii_case(&connection.owner) {
            return Ok(true);
        }
        let repository = self.ports.repositories.get_by_full_name(full_name).await?;
        Ok(repository.is_some_and(|repository| repository.connection_id == connection.id))
    }

    async fn sync_after_push(&self, full_name: &str) -> AppResult<bool> {
        let repository = self.ports.repositories.get_by_full_name(full_name).await?;
        let Some(repository) = repository.filter(|r| r.enabled) else { return Ok(false) };
        match self.trigger_sync(repository.id, "webhook", 0.0).await {
            // A sync that is already running covers this push.
            Ok(_) | Err(AppError::SyncAlreadyRunning(_)) => Ok(true),
            Err(error) if error.is_refusal() => Ok(false),
            Err(error) => Err(error),
        }
    }

    async fn rediscover(&self, installation_id: Option<&str>) -> AppResult<bool> {
        let Some(installation_id) = installation_id else { return Ok(false) };
        let Some(connection) = self.installation(installation_id).await? else {
            return Ok(false);
        };
        self.discover(connection.id).await?;
        Ok(true)
    }
}
