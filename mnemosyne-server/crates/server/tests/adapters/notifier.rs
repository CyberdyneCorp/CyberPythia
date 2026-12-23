use mnemosyne_core::ports::Notifier;
use mnemosyne_server::notifier::WebhookNotifier;
use serde_json::json;
use wiremock::{MockServer, ResponseTemplate};

use crate::{http, on};

#[tokio::test]
async fn without_a_url_nothing_is_sent() {
    let notifier = WebhookNotifier::new(http(), "", false).unwrap();
    assert!(!notifier.is_configured());
    assert!(!notifier.send(&json!({"text": "hi"})).await);
}

#[tokio::test]
async fn only_successful_answers_count_as_delivered() {
    for (status, delivered) in [(200, true), (204, true), (302, false), (500, false)] {
        let server = MockServer::start().await;
        on(&server, "POST", "/hook", ResponseTemplate::new(status)).await;
        let url = format!("{}/hook", server.uri());
        let notifier = WebhookNotifier::new(http(), &url, true).unwrap();
        assert!(notifier.is_configured());
        assert_eq!(notifier.send(&json!({"text": "hi"})).await, delivered, "{status}");
        let request = &server.received_requests().await.unwrap()[0];
        assert_eq!(request.body_json::<serde_json::Value>().unwrap(), json!({"text": "hi"}));
    }
    let unreachable = WebhookNotifier::new(http(), "http://127.0.0.1:1/", true).unwrap();
    assert!(!unreachable.send(&json!({})).await);
}

#[test]
fn internal_urls_are_refused_at_startup() {
    for url in ["http://169.254.169.254/", "https://10.0.0.5/hook", "http://localhost:9000/hook"] {
        assert!(WebhookNotifier::new(http(), url, false).is_err(), "{url}");
    }
}
