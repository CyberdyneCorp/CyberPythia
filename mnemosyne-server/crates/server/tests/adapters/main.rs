//! Tests of the adapters for external services, against mock servers and a real S3 store.
#![allow(clippy::unwrap_used)]

mod auth;
mod config;
mod github;
mod github_app;
mod healthcheck;
mod notifier;
mod object_storage;
mod openai;
mod rsa;

use std::collections::HashMap;

use mnemosyne_server::config::Settings;
use serde_json::Value;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn http() -> reqwest::Client {
    mnemosyne_server::http::client().unwrap()
}

/// Settings with these variables set and defaults for the rest.
fn settings(values: &[(&str, &str)]) -> Settings {
    let values = values.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
    Settings::from_values(values.collect::<HashMap<_, _>>()).unwrap()
}

fn json(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

async fn on(server: &MockServer, verb: &str, route: &str, answer: ResponseTemplate) {
    Mock::given(method(verb)).and(path(route)).respond_with(answer).mount(server).await;
}

/// Answers the next request only; later requests get the answers mounted after this one.
async fn once(server: &MockServer, verb: &str, route: &str, answer: ResponseTemplate) {
    let mock = Mock::given(method(verb)).and(path(route)).respond_with(answer);
    mock.up_to_n_times(1).mount(server).await;
}

async fn calls(server: &MockServer, route: &str) -> usize {
    let requests = server.received_requests().await.unwrap();
    requests.iter().filter(|request| request.url.path() == route).count()
}
