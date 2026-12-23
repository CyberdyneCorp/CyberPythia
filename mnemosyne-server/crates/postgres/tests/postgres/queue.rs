use std::time::Duration;

use mnemosyne_core::domain::entities::SyncJob;
use mnemosyne_core::domain::enums::{IndexingMode, SyncStatus};
use mnemosyne_core::ports::{Job, JobQueue, SyncJobStore};
use mnemosyne_postgres::{PgJobQueue, PgStore};
use sqlx::PgPool;
use uuid::Uuid;

use crate::add_repository;

const LEASE: Duration = Duration::from_secs(60);
/// A lease that has expired as soon as it is granted.
const NO_LEASE: Duration = Duration::ZERO;

fn queue(pool: &PgPool) -> PgJobQueue {
    PgJobQueue::new(pool.clone(), LEASE)
}

fn sync(repository_id: Uuid) -> Job {
    Job::SyncRepository { repository_id, job_id: Uuid::new_v4() }
}

fn deletion() -> Job {
    Job::DeleteConnection { connection_id: Uuid::new_v4() }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_job_runs_once_and_survives_a_restart(pool: PgPool) {
    let job = deletion();
    queue(&pool).enqueue(&job, 0.0).await.unwrap();

    let restarted = queue(&pool);
    let claimed = restarted.claim().await.unwrap().unwrap();
    assert_eq!((&claimed.job, claimed.attempt), (&job, 1));
    assert_eq!(restarted.claim().await.unwrap(), None, "another worker must not get it");
    assert!(restarted.renew(&claimed).await.unwrap());
    restarted.finish(&claimed).await.unwrap();
    assert!(!restarted.renew(&claimed).await.unwrap());
    assert_eq!(restarted.claim().await.unwrap(), None);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_delayed_job_waits(pool: PgPool) {
    let queue = queue(&pool);
    queue.enqueue(&deletion(), 3600.0).await.unwrap();
    assert_eq!(queue.claim().await.unwrap(), None);
    let now = deletion();
    queue.enqueue(&now, 0.0).await.unwrap();
    assert_eq!(queue.claim().await.unwrap().unwrap().job, now);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn the_job_of_a_killed_worker_runs_again(pool: PgPool) {
    let id = add_repository(&PgStore::new(pool.clone()), "acme/a").await.id;
    let killed = PgJobQueue::new(pool.clone(), NO_LEASE);
    killed.enqueue(&sync(id), 0.0).await.unwrap();
    let lost = killed.claim().await.unwrap().unwrap();

    let other = queue(&pool);
    let retried = other.claim().await.unwrap().unwrap();
    assert_eq!((&retried.job, retried.attempt), (&lost.job, 2));
    // The first worker turns out to be alive: it can no longer touch the job.
    assert!(!killed.renew(&lost).await.unwrap());
    killed.finish(&lost).await.unwrap();
    killed.release(&lost).await.unwrap();
    assert!(other.is_syncing(id).await.unwrap());
    other.finish(&retried).await.unwrap();
    assert!(!other.is_syncing(id).await.unwrap(), "the repository must not stay locked");
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_released_job_is_available_at_once(pool: PgPool) {
    let queue = queue(&pool);
    queue.enqueue(&deletion(), 0.0).await.unwrap();
    let claimed = queue.claim().await.unwrap().unwrap();
    queue.release(&claimed).await.unwrap();
    assert_eq!(queue.claim().await.unwrap().unwrap().job, claimed.job);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn syncs_of_one_repository_run_one_after_another(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let a = add_repository(&store, "acme/a").await.id;
    let b = add_repository(&store, "acme/b").await.id;
    let queue = queue(&pool);
    let jobs = [sync(a), sync(a), sync(b)];
    for job in &jobs {
        queue.enqueue(job, 0.0).await.unwrap();
    }
    assert!(!queue.is_syncing(a).await.unwrap());
    let first = queue.claim().await.unwrap().unwrap();
    let second = queue.claim().await.unwrap().unwrap();
    assert_eq!((&first.job, &second.job), (&jobs[0], &jobs[2]));
    assert_eq!(queue.claim().await.unwrap(), None);
    queue.finish(&first).await.unwrap();
    assert_eq!(queue.claim().await.unwrap().unwrap().job, jobs[1]);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn competing_workers_never_share_a_repository(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let queue = queue(&pool);
    for name in ["acme/a", "acme/b", "acme/c"] {
        let id = add_repository(&store, name).await.id;
        for _ in 0..4 {
            queue.enqueue(&sync(id), 0.0).await.unwrap();
        }
    }
    let mut workers = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let queue = queue.clone();
        workers.spawn(async move { queue.claim().await.unwrap() });
    }
    let mut repositories: Vec<Uuid> = workers
        .join_all()
        .await
        .into_iter()
        .flatten()
        .map(|claimed| match claimed.job {
            Job::SyncRepository { repository_id, .. } => repository_id,
            Job::DeleteConnection { .. } => unreachable!("only syncs were queued"),
        })
        .collect();
    let claimed = repositories.len();
    repositories.sort_unstable();
    repositories.dedup();
    assert!(claimed > 0);
    assert_eq!(repositories.len(), claimed);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn the_daily_run_is_claimed_once_per_day(pool: PgPool) {
    let queue = queue(&pool);
    let day = "2026-12-23".parse().unwrap();
    let (a, b) = tokio::join!(queue.claim_daily_run(day), queue.claim_daily_run(day));
    assert_ne!(a.unwrap(), b.unwrap());
    assert!(queue.claim_daily_run(day.succ_opt().unwrap()).await.unwrap());
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn syncs_missing_from_the_queue_are_failed(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let id = add_repository(&store, "acme/a").await.id;
    let queue = queue(&pool);
    let job = |status| {
        let mut job = SyncJob::new(id, IndexingMode::DocsOnly, None);
        job.status = status;
        job
    };
    let lost = job(SyncStatus::Pending);
    let queued = job(SyncStatus::Pending);
    let done = job(SyncStatus::Succeeded);
    for job in [&lost, &queued, &done] {
        SyncJobStore::save(&store, job).await.unwrap();
    }
    let waiting = Job::SyncRepository { repository_id: id, job_id: queued.id };
    queue.enqueue(&waiting, 0.0).await.unwrap();

    assert_eq!(queue.fail_lost_syncs().await.unwrap(), 1);
    let status = async |id| SyncJobStore::get(&store, id).await.unwrap().unwrap().status;
    assert_eq!(status(lost.id).await, SyncStatus::Failed);
    assert_eq!(status(queued.id).await, SyncStatus::Pending);
    assert_eq!(status(done.id).await, SyncStatus::Succeeded);
}
