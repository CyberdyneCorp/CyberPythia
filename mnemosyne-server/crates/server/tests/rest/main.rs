//! Tests of the REST API over in-memory ports.
#![allow(clippy::unwrap_used)]

mod access;
mod administration;
mod contract;
mod intelligence;
mod rate_limits;
mod repositories;
mod webhooks;

use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use mnemosyne_core::domain::entities::Repository;
use mnemosyne_core::domain::identity::CallerIdentity;
use mnemosyne_core::ports::{AuthError, Authenticator};
use mnemosyne_core::testing::TestApp;
use mnemosyne_server::auth::ApiKeyAuthenticator;
use mnemosyne_server::config::Settings;
use mnemosyne_server::rest::{self, Component, Probe};
use serde_json::Value;
use tower::ServiceExt;

const ADMIN: &str = "admin";
const USER: &str = "user";
const NO_TOKEN: &str = "";

/// Knows one token per kind of caller.
struct Tokens;

#[async_trait]
impl Authenticator for Tokens {
    async fn verify(
        &self,
        token: &str,
        force_introspection: bool,
    ) -> Result<CallerIdentity, AuthError> {
        let entitled = |entitlement: &str| CallerIdentity {
            subject: format!("{token}-1"),
            entitlements: [entitlement.to_owned()].into(),
            ..CallerIdentity::default()
        };
        let user = entitled("mnemosyne");
        match token {
            USER | "other-user" => Ok(user),
            ADMIN => Ok(CallerIdentity { is_admin: true, ..user }),
            "scope-admin" => {
                Ok(CallerIdentity { scopes: ["mnemosyne:admin".to_owned()].into(), ..user })
            }
            "revoked-admin" if !force_introspection => {
                Ok(CallerIdentity { is_admin: true, ..user })
            }
            "agent" => Ok(CallerIdentity {
                entitlements: BTreeSet::new(),
                audiences: ["mnemosyne".to_owned()].into(),
                ..user
            }),
            "read-only" => Ok(CallerIdentity { is_read_only: true, ..user }),
            "cyberdyne-only" => Ok(entitled("mnemosyne:cyberdyne")),
            "unentitled" => Ok(entitled("other")),
            "auth-down" => Err(AuthError::Unavailable("identity provider at 10.0.0.1".to_owned())),
            _ => Err(AuthError::InvalidToken("unknown token".to_owned())),
        }
    }
}

struct Works;

#[async_trait]
impl Probe for Works {
    async fn check(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

struct Breaks;

#[async_trait]
impl Probe for Breaks {
    async fn check(&self) -> anyhow::Result<()> {
        anyhow::bail!("connection to secret-host refused")
    }
}

struct Api {
    test: TestApp,
    router: Router,
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|_| panic!("not JSON: {}", self.text))
    }

    /// The body, after checking the status.
    #[track_caller]
    fn ok(self, status: u16) -> Value {
        assert_eq!(self.status, status, "{}", self.text);
        if self.text.is_empty() { Value::Null } else { self.json() }
    }

    /// The error message, after checking status and code.
    #[track_caller]
    fn error(self, status: u16, code: &str) -> String {
        assert_eq!(self.status, status, "{}", self.text);
        let error = &self.json()["error"];
        assert_eq!(error["code"], code, "{error}");
        assert_eq!(error["correlation_id"].as_str().unwrap().len(), 32);
        error["message"].as_str().unwrap().to_owned()
    }
}

impl Api {
    fn new() -> Self {
        Self::with(&[])
    }

    /// With these environment variables.
    fn with(variables: &[(&str, &str)]) -> Self {
        let components = vec![
            Component { name: "database", probe: Arc::new(Works) },
            Component { name: "object_storage", probe: Arc::new(Breaks) },
        ];
        Self::build(variables, components)
    }

    fn build(variables: &[(&str, &str)], components: Vec<Component>) -> Self {
        let variables = variables.iter().map(|(name, value)| ((*name).into(), (*value).into()));
        let settings = Settings::from_values(variables.collect()).unwrap();
        let test = TestApp::default();
        let app = Arc::new(test.app.clone());
        let authenticator = Arc::new(ApiKeyAuthenticator::new(
            test.store.clone(),
            Arc::new(Tokens),
            "mnemosyne".to_owned(),
        ));
        let router = rest::router(app, authenticator, components, Arc::new(settings));
        Self { test, router }
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, usize::MAX).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        Reply { status: parts.status, headers: parts.headers, text }
    }

    async fn call(&self, method: Method, path: &str, token: &str, body: Option<Value>) -> Reply {
        let mut request = Request::builder().method(method).uri(path);
        if !token.is_empty() {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        self.send(request.body(body).unwrap()).await
    }

    async fn get(&self, token: &str, path: &str) -> Reply {
        self.call(Method::GET, path, token, None).await
    }

    async fn post(&self, token: &str, path: &str, body: Value) -> Reply {
        self.call(Method::POST, path, token, Some(body)).await
    }

    async fn delete(&self, token: &str, path: &str) -> Reply {
        self.call(Method::DELETE, path, token, None).await
    }

    fn add(&self, repository: Repository) -> Repository {
        self.test.store.tables().repositories.push(repository.clone());
        repository
    }

    /// Operation, target and outcome of the latest audit entry.
    fn last_audit(&self) -> (String, Option<String>, String) {
        let tables = self.test.store.tables();
        let entry = tables.audit.last().expect("an audit entry").clone();
        (entry.operation, entry.target, entry.outcome)
    }
}
