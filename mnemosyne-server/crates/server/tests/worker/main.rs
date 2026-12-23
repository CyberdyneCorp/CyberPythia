//! Tests of the worker with the queue in a real database. The rest is in memory.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use mnemosyne_core::App;
use mnemosyne_core::domain::entities::{GitHubConnection, Repository, SyncJob, now};
use mnemosyne_core::domain::enums::{ConnectionKind, ConnectionStatus, IndexingMode, SyncStatus};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::ports::{ConnectionStore, Job, JobQueue, PortResult, RepositoryStore};
use mnemosyne_core::testing::{TestApp, repository};
use mnemosyne_postgres::{PgJobQueue, PgStore};
use mnemosyne_server::worker::Worker;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const LEASE: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(3600);

/// What a job does when it needs the connection.
#[derive(Clone, Copy, PartialEq)]
enum Behavior {
    Succeed,
    Fail,
    Panic,
    Hang,
}

/// Connections that jobs get stuck on.
struct Connections {
    behavior: Behavior,
    calls: AtomicUsize,
}

impl Connections {
    async fn act(&self) -> PortResult<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match self.behavior {
            Behavior::Succeed => Ok(()),
            Behavior::Fail => anyhow::bail!("failed on purpose"),
            Behavior::Panic => panic!("panicked on purpose"),
            Behavior::Hang => std::future::pending().await,
        }
    }
}

#[async_trait]
impl ConnectionStore for Connections {
    async fn save(&self, _: &GitHubConnection) -> PortResult<()> {
        unreachable!()
    }
    async fn get(&self, _: Uuid) -> PortResult<Option<GitHubConnection>> {
        self.act().await.map(|()| None)
    }
    async fn get_by_owner(&self, _: &str) -> PortResult<Option<GitHubConnection>> {
        unreachable!()
    }
    async fn list_all(&self) -> PortResult<Vec<GitHubConnection>> {
        unreachable!()
    }
    async fn delete(&self, _: Uuid) -> PortResult<()> {
        self.act().await
    }
}

struct World {
    pool: PgPool,
    queue: Arc<PgJobQueue>,
    test: TestApp,
    connections: Arc<Connections>,
    app: Arc<App>,
}

struct Running {
    stop: CancellationToken,
    task: JoinHandle<anyhow::Result<()>>,
}

impl Running {
    async fn stop(self) {
        self.stop.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(5), self.task).await;
        ended.expect("the worker stops soon").unwrap().unwrap();
    }
}

impl World {
    fn new(pool: PgPool, behavior: Behavior, lease: Duration) -> Self {
        let test = TestApp::default();
        let connections = Arc::new(Connections { behavior, calls: AtomicUsize::new(0) });
        let mut app = test.app.clone();
        app.ports.connections = connections.clone();
        let queue = Arc::new(PgJobQueue::new(pool.clone(), lease));
        Self { pool, queue, test, connections, app: Arc::new(app) }
    }

    fn start(&self, timeout: Duration) -> Running {
        let stop = CancellationToken::new();
        let worker = Worker::new(self.app.clone(), self.queue.clone()).with_timeout(timeout);
        Running { stop: stop.clone(), task: tokio::spawn(worker.run(stop)) }
    }

    async fn enqueue_deletion(&self) {
        let job = Job::DeleteConnection { connection_id: Uuid::new_v4() };
        self.queue.enqueue(&job, 0.0).await.unwrap();
    }

    /// Queue a sync. Its repository must exist in the database too.
    async fn enqueue_sync(&self, name: &str) -> SyncJob {
        let repository = self.add_repository(name).await;
        let sync = SyncJob::new(repository.id, IndexingMode::DocsOnly, None);
        {
            let mut tables = self.test.store.tables();
            tables.repositories.push(repository.clone());
            tables.sync_jobs.push(sync.clone());
        }
        let job = Job::SyncRepository { repository_id: repository.id, job_id: sync.id };
        self.queue.enqueue(&job, 0.0).await.unwrap();
        sync
    }

    async fn add_repository(&self, name: &str) -> Repository {
        let store = PgStore::new(self.pool.clone());
        let connection = GitHubConnection {
            id: Uuid::new_v4(),
            owner: name.to_owned(),
            owner_type: "Organization".to_owned(),
            kind: ConnectionKind::Pat,
            encrypted_token: None,
            token_hint: String::new(),
            app_id: None,
            installation_id: None,
            encrypted_private_key: None,
            encrypted_webhook_secret: None,
            permissions: vec![],
            status: ConnectionStatus::Active,
            created_at: Some(now()),
            updated_at: Some(now()),
        };
        ConnectionStore::save(&store, &connection).await.unwrap();
        let repository = Repository { connection_id: connection.id, ..repository(name) };
        unrestricted(RepositoryStore::save(&store, &repository)).await.unwrap();
        repository
    }

    fn calls(&self) -> usize {
        self.connections.calls.load(Ordering::SeqCst)
    }

    fn status(&self, sync: &SyncJob) -> SyncStatus {
        let tables = self.test.store.tables();
        tables.sync_jobs.iter().find(|job| job.id == sync.id).unwrap().status
    }

    async fn queued(&self) -> i64 {
        self.count("SELECT count(*) FROM jobs").await
    }

    async fn waiting(&self) -> i64 {
        self.count("SELECT count(*) FROM jobs WHERE lease_expires_at IS NULL").await
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }
}

/// Wait until the condition is true.
async fn until(mut condition: impl AsyncFnMut() -> bool) {
    let wait = async {
        while !condition().await {
            sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect("this happens in time");
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn every_queued_job_runs_once(pool: PgPool) {
    let world = World::new(pool, Behavior::Succeed, LEASE);
    for _ in 0..10 {
        world.enqueue_deletion().await;
    }
    let worker = world.start(LONG);
    until(async || world.queued().await == 0).await;
    worker.stop().await;
    assert_eq!(world.calls(), 10);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn at_most_four_jobs_run_at_once(pool: PgPool) {
    let world = World::new(pool, Behavior::Hang, LEASE);
    for _ in 0..6 {
        world.enqueue_deletion().await;
    }
    let worker = world.start(LONG);
    until(async || world.calls() == 4).await;
    sleep(Duration::from_millis(1200)).await; // Longer than the poll interval.
    assert_eq!((world.calls(), world.waiting().await), (4, 2));

    // Stopping gives them back.
    worker.stop().await;
    assert_eq!((world.queued().await, world.waiting().await), (6, 6));
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_job_that_fails_or_panics_ends_alone(pool: PgPool) {
    for behavior in [Behavior::Fail, Behavior::Panic] {
        let world = World::new(pool.clone(), behavior, LEASE);
        let first = world.enqueue_sync(&format!("acme/{}", Uuid::new_v4())).await;
        world.enqueue_deletion().await;
        let second = world.enqueue_sync(&format!("acme/{}", Uuid::new_v4())).await;
        let worker = world.start(LONG);
        until(async || world.queued().await == 0).await;
        assert!(!worker.task.is_finished());
        worker.stop().await;
        assert_eq!(world.calls(), 3);
        assert_eq!(world.status(&first), SyncStatus::Failed);
        assert_eq!(world.status(&second), SyncStatus::Failed);
    }
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_job_that_takes_too_long_is_stopped(pool: PgPool) {
    let world = World::new(pool, Behavior::Hang, LEASE);
    let sync = world.enqueue_sync("acme/slow").await;
    let worker = world.start(Duration::from_millis(100));
    until(async || world.queued().await == 0).await;
    worker.stop().await;
    assert_eq!((world.calls(), world.status(&sync)), (1, SyncStatus::Failed));
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_running_job_stays_with_its_worker(pool: PgPool) {
    let world = World::new(pool, Behavior::Hang, Duration::from_millis(400));
    world.enqueue_deletion().await;
    let (one, two) = (world.start(LONG), world.start(LONG));
    until(async || world.calls() == 1).await;
    sleep(Duration::from_millis(1500)).await; // Longer than the lease and the poll interval.
    assert_eq!(world.calls(), 1);
    one.stop().await;
    two.stop().await;
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_job_of_a_worker_that_died_starts_over(pool: PgPool) {
    let world = World::new(pool, Behavior::Hang, Duration::from_millis(300));
    world.enqueue_deletion().await;
    let dead = world.start(LONG);
    until(async || world.calls() == 1).await;
    // Supervision runs in tasks that the worker owns, so they end with it.
    dead.task.abort();
    let worker = world.start(LONG);
    until(async || world.calls() == 2).await;
    worker.stop().await;
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_job_that_was_deleted_stops(pool: PgPool) {
    let world = World::new(pool, Behavior::Hang, Duration::from_millis(200));
    world.enqueue_sync("acme/deleted").await;
    let worker = world.start(LONG);
    until(async || world.calls() == 1).await;
    sqlx::query("DELETE FROM repositories").execute(&world.pool).await.unwrap();
    // Only the worker and the test hold the application once the job has stopped.
    let idle = Arc::strong_count(&world.app);
    until(async || Arc::strong_count(&world.app) < idle).await;
    worker.stop().await;
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_job_that_keeps_stopping_the_process_is_given_up(pool: PgPool) {
    let world = World::new(pool, Behavior::Succeed, LEASE);
    let sync = world.enqueue_sync("acme/bomb").await;
    sqlx::query("UPDATE jobs SET attempts = 5").execute(&world.pool).await.unwrap();
    let worker = world.start(LONG);
    until(async || world.queued().await == 0).await;
    worker.stop().await;
    assert_eq!((world.calls(), world.status(&sync)), (0, SyncStatus::Failed));
}
