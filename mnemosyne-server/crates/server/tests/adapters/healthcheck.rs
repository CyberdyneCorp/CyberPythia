use mnemosyne_server::healthcheck::check;
use mnemosyne_server::server::Role;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::settings;

async fn api(status: u16) -> MockServer {
    let server = MockServer::start().await;
    let answer = ResponseTemplate::new(status);
    Mock::given(path("/api/v1/health")).respond_with(answer).mount(&server).await;
    server
}

#[tokio::test]
async fn the_api_must_report_to_be_healthy() {
    for (status, is_healthy) in [(200, true), (503, false)] {
        let server = api(status).await;
        let port = server.address().port().to_string();
        let result = check(&settings(&[("API_PORT", &port)]), &[Role::Api]).await;
        assert_eq!(result.is_ok(), is_healthy, "{status}");
    }
}

#[tokio::test]
async fn only_the_selected_roles_must_listen() {
    let server = api(200).await;
    let port = server.address().port().to_string();
    // Nothing listens on port 1.
    let settings = settings(&[("API_PORT", &port), ("MCP_PORT", &port), ("WEB_PORT", "1")]);
    assert!(check(&settings, &[Role::Api, Role::Mcp, Role::Worker]).await.is_ok());
    let error = check(&settings, &[Role::Api, Role::Web]).await.unwrap_err();
    assert_eq!(error.to_string(), "port 1 is not open");
}
