//! Tests of the MCP server over in-memory ports.
#![allow(clippy::unwrap_used)]

mod access;
mod contract;
mod oauth;
mod tools;
mod transport;

#[path = "../common/schemas.rs"]
mod schemas;
#[path = "../common/tokens.rs"]
mod tokens;

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use mnemosyne_core::domain::entities::Repository;
use mnemosyne_core::testing::TestApp;
use mnemosyne_server::auth::ApiKeyAuthenticator;
use mnemosyne_server::config::Settings;
use mnemosyne_server::mcp::{self, OAuth};
use serde_json::{Value, json};
use tower::ServiceExt;

use self::tokens::Tokens;

const USER: &str = "user";

struct Mcp {
    test: TestApp,
    router: Router,
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
}

impl Mcp {
    fn new() -> Self {
        Self::with(&[])
    }

    /// With these environment variables.
    fn with(variables: &[(&str, &str)]) -> Self {
        Self::build(variables, |_| None)
    }

    fn build(variables: &[(&str, &str)], oauth: impl FnOnce(&Settings) -> Option<OAuth>) -> Self {
        let variables = variables.iter().map(|(name, value)| ((*name).into(), (*value).into()));
        let settings = Settings::from_values(variables.collect()).unwrap();
        let test = TestApp::default();
        let authenticator = Arc::new(ApiKeyAuthenticator::new(
            test.store.clone(),
            Arc::new(Tokens),
            "mnemosyne".to_owned(),
        ));
        let router = mcp::router(
            Arc::new(test.app.clone()),
            authenticator,
            oauth(&settings).as_ref(),
            &settings,
        );
        Self { test, router }
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, usize::MAX).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        Reply { status: parts.status, headers: parts.headers, text }
    }

    /// The result of a JSON-RPC request.
    async fn request(&self, token: Option<&str>, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let mut request = post(&body);
        if let Some(token) = token {
            let value = format!("Bearer {token}").parse().unwrap();
            request.headers_mut().insert("authorization", value);
        }
        let reply = self.send(request).await;
        assert_eq!(reply.status, 200, "{}", reply.text);
        let mut answer: Value = serde_json::from_str(&reply.text).unwrap();
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].take()
    }

    async fn call(&self, token: Option<&str>, tool: &str, arguments: Value) -> Value {
        self.request(token, "tools/call", json!({ "name": tool, "arguments": arguments })).await
    }

    /// The structured result of a call by a user.
    async fn ok(&self, tool: &str, arguments: Value) -> Value {
        let mut result = self.call(Some(USER), tool, arguments).await;
        assert_eq!(result["isError"], false, "{result}");
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        let mut content = result["structuredContent"].take();
        if result["_meta"]["fastmcp"]["wrap_result"] == true {
            content = content["result"].take();
        }
        assert_eq!(text, content, "text and structured content are the same");
        content
    }

    /// The code of the explained error of a call by a user.
    async fn refused(&self, tool: &str, arguments: Value) -> String {
        let content = self.ok(tool, arguments).await;
        content["error"]["code"].as_str().unwrap_or_else(|| panic!("{content}")).to_owned()
    }

    /// The message of a call that fails.
    async fn fails(&self, token: Option<&str>, tool: &str, arguments: Value) -> String {
        let result = self.call(token, tool, arguments).await;
        assert_eq!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }

    fn add(&self, repository: Repository) -> Repository {
        self.test.store.tables().repositories.push(repository.clone());
        repository
    }
}

fn post(body: &Value) -> Request<Body> {
    Request::post("/mcp")
        .header("host", "localhost:8100")
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}
