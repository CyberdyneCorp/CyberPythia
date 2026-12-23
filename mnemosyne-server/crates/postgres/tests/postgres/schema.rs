use mnemosyne_postgres::{MIGRATOR, SchemaError, prepare_schema};
use sqlx::{AssertSqlSafe, PgPool};

/// A database as the Python release leaves it, with one stored organization.
async fn python_database(pool: &PgPool) {
    let baseline = MIGRATOR.iter().next().unwrap().sql.clone();
    sqlx::raw_sql(baseline).execute(pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO organizations VALUES ('6f0c1d3e-0000-4000-8000-000000000001', 'acme', false)",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    let sql = AssertSqlSafe(format!("SELECT count(*) FROM {table}"));
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn tables(pool: &PgPool) -> i64 {
    count(pool, "pg_tables WHERE schemaname = 'public'").await
}

#[sqlx::test(migrations = false)]
async fn an_empty_database_gets_the_complete_schema(pool: PgPool) {
    prepare_schema(&pool).await.unwrap();
    assert_eq!(count(&pool, "jobs").await, 0);
    assert_eq!(count(&pool, "repositories").await, 0);
    prepare_schema(&pool).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_database_of_the_python_release_is_adopted_with_its_rows(pool: PgPool) {
    python_database(&pool).await;
    prepare_schema(&pool).await.unwrap();
    assert_eq!(count(&pool, "organizations").await, 1);
    assert_eq!(count(&pool, "jobs").await, 0);
    assert_eq!(count(&pool, "alembic_version WHERE version_num = '0010'").await, 1);
    prepare_schema(&pool).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn an_earlier_revision_is_refused_without_changes(pool: PgPool) {
    python_database(&pool).await;
    sqlx::raw_sql("UPDATE alembic_version SET version_num = '0009'").execute(&pool).await.unwrap();
    let before = tables(&pool).await;

    let error = prepare_schema(&pool).await.unwrap_err();
    assert!(matches!(error.downcast_ref(), Some(SchemaError::UnsupportedRevision(_))));
    let message = error.to_string();
    assert!(message.contains("0009") && message.contains("0010"), "{message}");
    assert_eq!(tables(&pool).await, before);
}

#[sqlx::test(migrations = false)]
async fn a_foreign_database_is_refused_without_changes(pool: PgPool) {
    sqlx::raw_sql("CREATE TABLE customers (id int)").execute(&pool).await.unwrap();
    let error = prepare_schema(&pool).await.unwrap_err();
    assert!(matches!(error.downcast_ref(), Some(SchemaError::UnknownDatabase)));
    assert_eq!(tables(&pool).await, 1);
}

#[sqlx::test(migrations = false)]
async fn servers_starting_together_do_not_collide(pool: PgPool) {
    python_database(&pool).await;
    let (a, b) = tokio::join!(prepare_schema(&pool), prepare_schema(&pool));
    a.unwrap();
    b.unwrap();
    assert_eq!(count(&pool, "_sqlx_migrations").await, MIGRATOR.iter().count() as i64);
}
