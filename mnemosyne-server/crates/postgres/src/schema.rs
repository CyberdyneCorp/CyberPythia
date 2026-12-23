//! Creating the schema, or adopting the one of the Python release.

use mnemosyne_core::ports::PortResult;
use sqlx::PgPool;
use sqlx::migrate::Migrator;

pub static MIGRATOR: Migrator = sqlx::migrate!();

/// Migration that equals the schema of [`PYTHON_REVISION`].
const BASELINE: i64 = 1;
/// The last Alembic revision of the Python release.
const PYTHON_REVISION: &str = "0010";
/// Lock held while deciding what to do. Different from the one sqlx takes to migrate.
const SETUP_LOCK: i64 = 0x006d_6e65_6d6f;

#[derive(Debug, thiserror::Error)]
pub enum SchemaError {
    #[error(
        "the database is at revision {0} of the Python release, but {PYTHON_REVISION} is \
         required: start the last Python release once to upgrade it"
    )]
    UnsupportedRevision(String),
    #[error("the database has tables but was not created by Mnemosyne")]
    UnknownDatabase,
}

enum State {
    Empty,
    /// Created by the Python release and never opened by this server.
    Python,
    Current,
}

/// Bring the database to the current schema without touching existing rows.
///
/// Fails before any change when the database is neither empty nor at a supported revision.
pub async fn prepare_schema(pool: &PgPool) -> PortResult<()> {
    let mut connection = pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)").bind(SETUP_LOCK).execute(&mut *connection).await?;
    let result = migrate(pool).await;
    sqlx::query("SELECT pg_advisory_unlock($1)").bind(SETUP_LOCK).execute(&mut *connection).await?;
    result
}

async fn migrate(pool: &PgPool) -> PortResult<()> {
    if let State::Python = inspect(pool).await? {
        tracing::info!(revision = PYTHON_REVISION, "adopting the database of the Python release");
        MIGRATOR.skip(pool, Some(BASELINE)).await?;
    }
    MIGRATOR.run(pool).await?;
    Ok(())
}

async fn inspect(pool: &PgPool) -> PortResult<State> {
    if table_exists(pool, "alembic_version").await? {
        let revision: Option<String> =
            sqlx::query_scalar("SELECT version_num FROM alembic_version")
                .fetch_optional(pool)
                .await?;
        if revision.as_deref() != Some(PYTHON_REVISION) {
            let found = revision.unwrap_or_else(|| "(none)".to_owned());
            return Err(SchemaError::UnsupportedRevision(found).into());
        }
        let migrated = table_exists(pool, "_sqlx_migrations").await?;
        return Ok(if migrated { State::Current } else { State::Python });
    }
    let has_tables: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pg_tables WHERE schemaname = current_schema())",
    )
    .fetch_one(pool)
    .await?;
    if has_tables { Err(SchemaError::UnknownDatabase.into()) } else { Ok(State::Empty) }
}

async fn table_exists(pool: &PgPool, name: &str) -> PortResult<bool> {
    Ok(sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL").bind(name).fetch_one(pool).await?)
}
