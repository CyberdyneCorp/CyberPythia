//! Asks the server in the same container whether it works. The image has no shell or curl.

use std::net::Ipv4Addr;
use std::time::Duration;

use anyhow::Context;
use tokio::net::TcpStream;

use crate::config::Settings;
use crate::server::Role;

const TIMEOUT: Duration = Duration::from_secs(4);

/// Fails unless every port of `roles` is open and the API reports to be healthy.
pub async fn check(settings: &Settings, roles: &[Role]) -> anyhow::Result<()> {
    tokio::time::timeout(TIMEOUT, async {
        for role in roles {
            match role {
                Role::Api => check_api(settings.rest.port).await?,
                Role::Mcp => check_port(settings.mcp.port).await?,
                Role::Web => check_port(settings.web.port).await?,
                Role::Worker => {} // Ends the process when it fails.
            }
        }
        Ok(())
    })
    .await
    .context("the server does not answer in time")?
}

async fn check_api(port: u16) -> anyhow::Result<()> {
    let url = format!("http://127.0.0.1:{port}/api/v1/health");
    let client = reqwest::Client::builder().no_proxy().build()?;
    let response = client.get(url).send().await.context("the API does not answer")?;
    anyhow::ensure!(response.status().is_success(), "the API answers {}", response.status());
    Ok(())
}

async fn check_port(port: u16) -> anyhow::Result<()> {
    let connection = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;
    connection.with_context(|| format!("port {port} is not open"))?;
    Ok(())
}
