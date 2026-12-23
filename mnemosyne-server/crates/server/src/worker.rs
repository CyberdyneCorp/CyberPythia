//! Runs the queued jobs, and the daily run.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, Utc};
use mnemosyne_core::App;
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::error::AppResult;
use mnemosyne_core::ports::Job;
use mnemosyne_postgres::{ClaimedJob, PgJobQueue};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

use crate::config::Schedule;

const MAX_CONCURRENT_JOBS: usize = 4;
const JOB_TIMEOUT: Duration = Duration::from_secs(3600);
const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// A job that was started this often without an end probably stops the process.
const MAX_ATTEMPTS: i32 = 5;

#[derive(Clone)]
pub struct Worker {
    app: Arc<App>,
    queue: Arc<PgJobQueue>,
    timeout: Duration,
}

/// How the supervision of a job ended.
enum End {
    /// Finished, successfully or with a failure that was recorded.
    Done,
    /// Must be recorded as failed.
    GivenUp(String),
    /// The server is stopping.
    Interrupted,
    /// The job was deleted, or another worker has it.
    Lost,
}

impl Worker {
    pub fn new(app: Arc<App>, queue: Arc<PgJobQueue>) -> Self {
        Self { app, queue, timeout: JOB_TIMEOUT }
    }

    pub fn with_timeout(self, timeout: Duration) -> Self {
        Self { timeout, ..self }
    }

    /// Run jobs until `stop` is cancelled. Jobs that are running then start over later.
    pub async fn run(self, stop: CancellationToken) -> anyhow::Result<()> {
        self.fail_lost_syncs().await?;
        let mut running = JoinSet::new();
        while !stop.is_cancelled() {
            self.start_jobs(&mut running, &stop).await;
            tokio::select! {
                () = stop.cancelled() => {}
                () = sleep(POLL_INTERVAL) => {}
                Some(_) = running.join_next() => {}
            }
        }
        while running.join_next().await.is_some() {}
        Ok(())
    }

    async fn fail_lost_syncs(&self) -> anyhow::Result<()> {
        let lost = self.queue.fail_lost_syncs().await?;
        if lost > 0 {
            tracing::warn!(lost, "syncs from before the start were not queued and are now failed");
        }
        Ok(())
    }

    async fn start_jobs(&self, running: &mut JoinSet<()>, stop: &CancellationToken) {
        while running.len() < MAX_CONCURRENT_JOBS {
            match self.queue.claim().await {
                Ok(Some(claimed)) => {
                    running.spawn(self.clone().supervise(claimed, stop.clone()));
                }
                Ok(None) => return,
                Err(error) => {
                    tracing::error!(error = format!("{error:#}"), "cannot read the job queue");
                    return;
                }
            }
        }
    }

    async fn supervise(self, claimed: ClaimedJob, stop: CancellationToken) {
        let end = self.watch(&claimed, &stop).await;
        if let Err(error) = self.conclude(&claimed, end).await {
            // The lease expires, and the job starts over.
            tracing::error!(error = format!("{error:#}"), "cannot update the job queue");
        }
    }

    async fn conclude(&self, claimed: &ClaimedJob, end: End) -> anyhow::Result<()> {
        match end {
            End::Done => self.queue.finish(claimed).await,
            End::GivenUp(reason) => self.give_up(claimed, &reason).await,
            End::Interrupted => self.queue.release(claimed).await,
            End::Lost => {
                tracing::warn!(job = ?claimed.job, "stopped a job that no longer belongs here");
                Ok(())
            }
        }
    }

    /// Run a job in a task of its own, so that a panic ends only the job.
    async fn watch(&self, claimed: &ClaimedJob, stop: &CancellationToken) -> End {
        if claimed.attempt > MAX_ATTEMPTS {
            return End::GivenUp(format!("started {MAX_ATTEMPTS} times without an end"));
        }
        let work = perform(self.app.clone(), claimed.job.clone());
        let mut task = tokio::spawn(unrestricted(work));
        let end = tokio::select! {
            result = &mut task => return ended(result),
            () = self.keep(claimed) => End::Lost,
            () = sleep(self.timeout) => End::GivenUp("timed out".to_owned()),
            () = stop.cancelled() => End::Interrupted,
        };
        cancel(task).await;
        end
    }

    /// Renew the lease. Returns when the job is lost.
    async fn keep(&self, claimed: &ClaimedJob) {
        let lease = self.queue.lease();
        let mut expires_at = Instant::now() + lease;
        while Instant::now() < expires_at {
            sleep(lease / 4).await;
            let renewal = Instant::now();
            match self.queue.renew(claimed).await {
                Ok(true) => expires_at = renewal + lease,
                Ok(false) => return,
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "cannot renew the lease of a job");
                }
            }
        }
    }

    async fn give_up(&self, claimed: &ClaimedJob, reason: &str) -> anyhow::Result<()> {
        tracing::error!(job = ?claimed.job, reason, "giving up a job");
        if let Job::SyncRepository { job_id, .. } = claimed.job {
            self.app.abandon_sync(job_id).await?;
        }
        self.queue.finish(claimed).await
    }
}

fn ended(result: Result<AppResult<()>, tokio::task::JoinError>) -> End {
    match result {
        Ok(Ok(())) => End::Done,
        Ok(Err(error)) => End::GivenUp(error.to_string()),
        Err(error) => End::GivenUp(error.to_string()),
    }
}

/// Stop a task, and wait until it has stopped.
async fn cancel<T>(task: JoinHandle<T>) {
    task.abort();
    let _ = task.await;
}

async fn perform(app: Arc<App>, job: Job) -> AppResult<()> {
    match job {
        Job::SyncRepository { repository_id, job_id } => {
            let sync = app.run_sync(repository_id, job_id).await?;
            tracing::info!(%repository_id, status = %sync.status, "sync finished");
        }
        Job::DeleteConnection { connection_id } => {
            app.ports.connections.delete(connection_id).await?;
            tracing::info!(%connection_id, "connection deleted");
        }
    }
    Ok(())
}

/// Start the daily run at its time, until `stop` is cancelled.
pub async fn run_daily(
    app: Arc<App>,
    queue: Arc<PgJobQueue>,
    schedule: Schedule,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let Some(time) = NaiveTime::from_hms_opt(schedule.hour, schedule.minute, 0) else {
        anyhow::bail!("the time of the daily run is not valid");
    };
    loop {
        let next = next_run(Utc::now(), time);
        tracing::info!(%next, "daily run scheduled");
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = sleep_until(next) => {}
        }
        if is_ours(&queue, next.date_naive()).await {
            perform_daily(app.clone(), &stop).await;
        }
    }
}

/// Whether this worker does the daily run, and not another one.
async fn is_ours(queue: &PgJobQueue, day: NaiveDate) -> bool {
    queue.claim_daily_run(day).await.unwrap_or_else(|error| {
        tracing::error!(error = format!("{error:#}"), "cannot start the daily run");
        false
    })
}

async fn perform_daily(app: Arc<App>, stop: &CancellationToken) {
    let mut task = tokio::spawn(unrestricted(async move { app.run_daily().await }));
    tokio::select! {
        () = stop.cancelled() => cancel(task).await,
        result = &mut task => log_failure(result),
    }
}

fn log_failure<T>(result: Result<AppResult<T>, tokio::task::JoinError>) {
    let error = match result {
        Ok(Ok(_)) => return,
        Ok(Err(error)) => error.to_string(),
        Err(error) => error.to_string(),
    };
    tracing::error!(error, "the daily run failed");
}

fn next_run(now: DateTime<Utc>, time: NaiveTime) -> DateTime<Utc> {
    let today = now.date_naive().and_time(time).and_utc();
    if today > now { today } else { today + Days::new(1) }
}

/// Looks at the clock now and then, because a timer stands still while the computer sleeps.
async fn sleep_until(moment: DateTime<Utc>) {
    while let Ok(remaining) = (moment - Utc::now()).to_std() {
        if remaining.is_zero() {
            return;
        }
        sleep(remaining.min(Duration::from_secs(60))).await;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_daily_run_is_later_today_or_tomorrow() {
        let time = NaiveTime::from_hms_opt(3, 30, 0).unwrap();
        let next = |now: &str| next_run(now.parse().unwrap(), time).to_rfc3339();
        assert_eq!(next("2026-12-31T03:29:59Z"), "2026-12-31T03:30:00+00:00");
        assert_eq!(next("2026-12-31T03:30:00Z"), "2027-01-01T03:30:00+00:00");
        assert_eq!(next("2026-12-31T23:00:00Z"), "2027-01-01T03:30:00+00:00");
    }
}
