use chrono::TimeDelta;
use mnemosyne_core::domain::entities::now;
use mnemosyne_core::ports::{GitHubAppAuth, GitHubError};
use mnemosyne_server::github::AppAuthenticator;
use serde_json::{Value, json};
use wiremock::{MockServer, ResponseTemplate};

use crate::rsa::KEY;
use crate::{calls, http, on};

const TOKENS: &str = "/app/installations/99/access_tokens";
const CONVERSION: &str = "/app-manifests/code-1/conversions";

fn created(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(201).set_body_json(body)
}

async fn server_with(route: &str, answer: ResponseTemplate) -> (MockServer, AppAuthenticator) {
    let server = MockServer::start().await;
    on(&server, "POST", route, answer).await;
    let authenticator = AppAuthenticator::new(http(), &server.uri());
    (server, authenticator)
}

/// How many tokens are requested for two uses of one that expires after `lifetime`.
async fn requests_for(lifetime: Option<TimeDelta>) -> usize {
    let expires_at = lifetime.map(|lifetime| now() + lifetime);
    let answer = created(json!({"token": "ghs_abc", "expires_at": expires_at}));
    let (server, app) = server_with(TOKENS, answer).await;
    for _ in 0..2 {
        assert_eq!(app.installation_token("12345", "99", &KEY.pem).await.unwrap(), "ghs_abc");
    }
    calls(&server, TOKENS).await
}

#[tokio::test]
async fn installation_tokens_are_reused_until_shortly_before_they_expire() {
    assert_eq!(requests_for(Some(TimeDelta::hours(1))).await, 1);
    assert_eq!(requests_for(None).await, 1);
    assert_eq!(requests_for(Some(TimeDelta::seconds(30))).await, 2);
}

#[tokio::test]
async fn the_app_identifies_itself_with_a_short_lived_token() {
    let (server, app) = server_with(TOKENS, created(json!({"token": "t"}))).await;
    app.installation_token("12345", "99", &KEY.pem).await.unwrap();

    let request = &server.received_requests().await.unwrap()[0];
    let bearer = request.headers["authorization"].to_str().unwrap();
    let jwks = jsonwebtoken::DecodingKey::from_jwk(&serde_json::from_value(KEY.jwk("k")).unwrap());
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.set_issuer(&["12345"]);
    let token = bearer.strip_prefix("Bearer ").unwrap();
    let claims = jsonwebtoken::decode::<Value>(token, &jwks.unwrap(), &validation).unwrap().claims;
    let lifetime = claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap();
    assert_eq!(lifetime, 600);
}

#[tokio::test]
async fn failures_are_reported_as_app_errors() {
    let (_server, app) = server_with(TOKENS, ResponseTemplate::new(404)).await;
    let unreachable = AppAuthenticator::new(http(), "http://127.0.0.1:1");
    for result in [
        app.installation_token("12345", "99", &KEY.pem).await,
        app.installation_token("12345", "99", "not-a-key").await,
        unreachable.installation_token("12345", "99", &KEY.pem).await,
    ] {
        assert!(matches!(result, Err(GitHubError::App(_))));
    }
}

#[tokio::test]
async fn a_manifest_code_is_exchanged_for_credentials() {
    let answer = created(json!({
        "id": 77, "pem": "PEM", "webhook_secret": null, "slug": "mnemosyne",
        "owner": {"login": "cyberdyne"}, "html_url": "https://github.com/apps/mnemosyne",
    }));
    let (_server, app) = server_with(CONVERSION, answer).await;
    let credentials = app.convert_manifest_code("code-1").await.unwrap();
    assert_eq!(credentials.app_id, "77");
    assert_eq!(credentials.private_key_pem, "PEM");
    assert_eq!(credentials.webhook_secret, "");
    assert_eq!(credentials.owner_login, "cyberdyne");

    let (_server, app) = server_with(CONVERSION, created(json!({"id": 77}))).await;
    assert!(matches!(app.convert_manifest_code("code-1").await, Err(GitHubError::App(_))));
}
