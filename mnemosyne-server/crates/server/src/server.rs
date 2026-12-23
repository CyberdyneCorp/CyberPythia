//! Runs the selected roles until the process is asked to stop.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::Router;
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::composition;
use crate::config::Settings;
use crate::mcp::OAuth;
use crate::worker::{self, Worker};
use crate::{mcp, rest, web};

/// How long open requests may take to finish. Docker kills the process 10 s after asking.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Role {
    /// The REST API.
    Api,
    /// The tools for agents.
    Mcp,
    /// Syncs and other background jobs.
    Worker,
    /// The web app.
    Web,
}

/// Run `roles` until `stop` is cancelled or one of them fails.
pub async fn run(
    settings: Settings,
    roles: &[Role],
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let settings = Arc::new(settings);
    let services = composition::build(&settings).await?;
    let mut tasks = JoinSet::new();
    if roles.contains(&Role::Api) {
        let router = rest::router(
            services.app.clone(),
            services.authenticator.clone(),
            services.components,
            settings.clone(),
        );
        tasks.spawn(serve(router, settings.rest.port, stop.clone()));
    }
    if roles.contains(&Role::Mcp) {
        let router = mcp::router(
            services.app.clone(),
            services.authenticator,
            services.oauth.as_ref(),
            &settings,
        );
        tasks.spawn(serve_mcp(router, services.oauth, settings.mcp.port, stop.clone()));
    }
    if roles.contains(&Role::Worker) {
        let worker = Worker::new(services.app.clone(), services.queue.clone());
        tasks.spawn(worker.run(stop.clone()));
        if settings.schedule.sync_enabled {
            let schedule = settings.schedule.clone();
            let daily = worker::run_daily(services.app, services.queue, schedule, stop.clone());
            tasks.spawn(daily);
        }
    }
    if roles.contains(&Role::Web) {
        let router = web::router(web::embedded(), &settings.web)?;
        tasks.spawn(serve(router, settings.web.port, stop.clone()));
    }
    let result = first_failure(&mut tasks).await;
    stop.cancel();
    let rest = async { while tasks.join_next().await.is_some() {} };
    if tokio::time::timeout(SHUTDOWN_TIMEOUT, rest).await.is_err() {
        tracing::warn!("stopping although some work is not finished");
    }
    result
}

/// Wait until all tasks end, or one fails.
async fn first_failure(tasks: &mut JoinSet<anyhow::Result<()>>) -> anyhow::Result<()> {
    while let Some(ended) = tasks.join_next().await {
        ended.context("a role crashed")??;
    }
    Ok(())
}

async fn serve_mcp(
    router: Router,
    oauth: Option<OAuth>,
    port: u16,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let clean_up = async {
        match oauth {
            Some(oauth) => oauth.clean_up(stop.clone()).await,
            None => Ok(()),
        }
    };
    tokio::try_join!(serve(router, port, stop.clone()), clean_up)?;
    Ok(())
}

async fn serve(router: Router, port: u16, stop: CancellationToken) -> anyhow::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .await
        .with_context(|| format!("cannot listen on port {port}"))?;
    tracing::info!(port, "listening");
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(stop.cancelled_owned())
        .await?;
    Ok(())
}
