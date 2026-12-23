//! Tests of the whole process: its roles, and its start and stop.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::net::{Ipv4Addr, TcpListener};
use std::time::Duration;

use mnemosyne_server::config::Settings;
use mnemosyne_server::healthcheck;
use mnemosyne_server::server::{self, Role};
use sqlx::{ConnectOptions, PgPool};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const ALL: [Role; 4] = [Role::Api, Role::Mcp, Role::Worker, Role::Web];

fn free_ports<const N: usize>() -> [String; N] {
    // All are open at the same time, so that they differ.
    let listeners = [(); N].map(|()| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
    listeners.map(|listener| listener.local_addr().unwrap().port().to_string())
}

fn settings(database: &PgPool) -> Settings {
    let [api, mcp, web] = free_ports();
    let variables = [
        ("APP_ENV", "test".to_owned()),
        ("DATABASE_URL", database.connect_options().to_url_lossy().to_string()),
        ("TOKEN_ENCRYPTION_KEY", "8Fbp2VYZbYSbi77Yv6y0kJ0hE-pO_TB0aq1V1jXcCAU=".to_owned()),
        ("MINIO_ENDPOINT", std::env::var("TEST_S3_ENDPOINT").unwrap()),
        ("MINIO_SECRET_KEY", "mnemosyne-secret".to_owned()),
        ("API_PORT", api),
        ("MCP_PORT", mcp),
        ("WEB_PORT", web),
    ];
    let variables = variables.map(|(name, value)| (name.to_owned(), value));
    Settings::from_values(HashMap::from(variables)).unwrap()
}

async fn is_healthy(settings: &Settings, roles: &[Role]) -> bool {
    healthcheck::check(settings, roles).await.is_ok()
}

async fn wait_until_healthy(settings: &Settings, roles: &[Role]) {
    let started = async {
        while !is_healthy(settings, roles).await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(10), started).await.expect("the server starts");
}

/// Without migrations, because an empty database is what the server must cope with.
#[sqlx::test(migrations = false)]
async fn selected_roles_run_until_the_server_is_stopped(database: PgPool) {
    let settings = settings(&database);
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let (settings, stop) = (settings.clone(), stop.clone());
        async move { server::run(settings, &[Role::Api, Role::Worker], stop).await }
    });
    wait_until_healthy(&settings, &[Role::Api]).await;
    assert!(!is_healthy(&settings, &[Role::Mcp]).await);
    assert!(!is_healthy(&settings, &[Role::Web]).await);

    stop.cancel();
    timeout(Duration::from_secs(5), running).await.expect("it stops soon").unwrap().unwrap();
    assert!(!is_healthy(&settings, &[Role::Api]).await);
}

#[sqlx::test(migrations = false)]
async fn a_role_that_cannot_start_ends_the_process(database: PgPool) {
    let settings = settings(&database);
    let _taken = TcpListener::bind((Ipv4Addr::UNSPECIFIED, settings.mcp.port)).unwrap();
    let run = server::run(settings.clone(), &[Role::Api, Role::Mcp], CancellationToken::new());
    let error = timeout(Duration::from_secs(20), run).await.expect("it ends").unwrap_err();
    assert_eq!(error.to_string(), format!("cannot listen on port {}", settings.mcp.port));
    assert!(!is_healthy(&settings, &[Role::Api]).await);
}

#[tokio::test]
async fn nothing_is_healthy_before_the_start() {
    let database = PgPool::connect_lazy("postgres://localhost/none").unwrap();
    assert!(!is_healthy(&settings(&database), &ALL).await);
}
