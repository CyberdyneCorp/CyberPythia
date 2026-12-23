use uuid::Uuid;

use super::App;
use crate::domain::entities::{AuditRecord, now};
use crate::domain::identity::CallerIdentity;
use crate::error::AppResult;

impl App {
    pub async fn record_audit(
        &self,
        caller: Option<&CallerIdentity>,
        operation: &str,
        target: Option<&str>,
    ) -> AppResult<()> {
        self.audit(caller, operation, target, "ok").await
    }

    pub async fn record_denied(
        &self,
        caller: Option<&CallerIdentity>,
        operation: &str,
        target: Option<&str>,
    ) -> AppResult<()> {
        self.audit(caller, operation, target, "denied").await
    }

    async fn audit(
        &self,
        caller: Option<&CallerIdentity>,
        operation: &str,
        target: Option<&str>,
        outcome: &str,
    ) -> AppResult<()> {
        let entry = AuditRecord {
            id: Uuid::new_v4(),
            subject: caller.map_or_else(|| "anonymous".to_owned(), |c| c.subject.clone()),
            client_id: caller.and_then(|c| c.client_id.clone()),
            operation: operation.to_owned(),
            target: target.map(str::to_owned),
            outcome: outcome.to_owned(),
            occurred_at: now(),
        };
        Ok(self.ports.audit.record(&entry).await?)
    }
}
