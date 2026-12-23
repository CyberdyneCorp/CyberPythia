use clap::{Args, Parser, Subcommand};
use mnemosyne_server::config::Settings;
use mnemosyne_server::healthcheck;
use mnemosyne_server::server::{self, Role};
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

/// GitHub context and memory layer for AI agents and humans.
#[derive(Parser)]
#[command(version)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server. Settings come from environment variables.
    Serve(Roles),
    /// Fail unless the server in this container works.
    Healthcheck(Roles),
}

#[derive(Args)]
struct Roles {
    /// What the process does.
    #[arg(long = "role", value_enum, value_delimiter = ',', default_values = ["api", "mcp", "worker", "web"])]
    roles: Vec<Role>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).init();
    match Arguments::parse().command {
        Command::Serve(Roles { roles }) => {
            let stop = CancellationToken::new();
            tokio::spawn(cancel_on_signal(stop.clone()));
            server::run(Settings::load()?, &roles, stop).await
        }
        Command::Healthcheck(Roles { roles }) => {
            healthcheck::check(&Settings::load()?, &roles).await
        }
    }
}

async fn cancel_on_signal(stop: CancellationToken) {
    let Ok(mut terminate) = signal(SignalKind::terminate()) else { return };
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    tracing::info!("stopping");
    stop.cancel();
}
