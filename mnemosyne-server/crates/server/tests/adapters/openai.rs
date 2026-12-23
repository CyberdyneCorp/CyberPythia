use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mnemosyne_core::ports::{Answerer, Embedder};
use mnemosyne_server::openai::OpenAi;
use serde_json::{Value, json};
use wiremock::{MockServer, Request, ResponseTemplate};

use crate::{calls, http, json as answer, on, once, settings};

const EMBEDDINGS: &str = "/embeddings";
const CHAT: &str = "/chat/completions";

fn client(server: &MockServer) -> OpenAi {
    let settings = settings(&[("OPENAI_API_KEY", "sk-test"), ("EMBEDDING_DIMENSIONS", "2")]);
    OpenAi::new(http(), &server.uri(), settings.openai)
}

/// Answers with one vector per input: its length in characters, and 0.5.
fn vectors(request: &Request) -> ResponseTemplate {
    let body: Value = request.body_json().unwrap();
    let vector = |text: &Value| {
        let length = text.as_str().unwrap().chars().count() as f32;
        let bytes = [length.to_le_bytes(), 0.5_f32.to_le_bytes()].concat();
        json!({"embedding": STANDARD.encode(bytes)})
    };
    let data: Vec<Value> = body["input"].as_array().unwrap().iter().map(vector).collect();
    answer(json!({"data": data}))
}

async fn server_with_vectors() -> MockServer {
    let server = MockServer::start().await;
    mount_vectors(&server).await;
    server
}

async fn mount_vectors(server: &MockServer) {
    use wiremock::Mock;
    use wiremock::matchers::path;
    Mock::given(path(EMBEDDINGS)).respond_with(vectors).mount(server).await;
}

fn error(status: u16, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"error": {"message": message}}))
}

#[tokio::test]
async fn texts_are_embedded_in_order_and_cut_to_the_limit() {
    let server = server_with_vectors().await;
    let long = "é".repeat(50_000);
    let vectors = client(&server).embed(&["ab", &long, "abc"]).await.unwrap();
    assert_eq!(vectors, [[2.0, 0.5], [16_000.0, 0.5], [3.0, 0.5]]);

    let request: Value = server.received_requests().await.unwrap()[0].body_json().unwrap();
    assert_eq!(request["model"], "text-embedding-3-small");
    assert_eq!(request["dimensions"], 2);
}

#[tokio::test]
async fn many_texts_are_sent_in_bounded_requests() {
    let server = server_with_vectors().await;
    let texts: Vec<String> = (1..=300).map(|length| "x".repeat(length)).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let vectors = client(&server).embed(&texts).await.unwrap();
    let lengths: Vec<usize> = vectors.iter().map(|vector| vector[0] as usize).collect();
    assert_eq!(lengths, (1..=300).collect::<Vec<_>>());
    assert_eq!(calls(&server, EMBEDDINGS).await, 3);

    let server = server_with_vectors().await;
    let long = "x".repeat(16_000);
    assert_eq!(client(&server).embed(&[long.as_str(); 20]).await.unwrap().len(), 20);
    assert_eq!(calls(&server, EMBEDDINGS).await, 2);
    assert!(client(&server).embed(&[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_input_with_too_many_tokens_is_cut_further() {
    let server = MockServer::start().await;
    once(&server, "POST", EMBEDDINGS, error(400, "maximum input length is 8192 tokens.")).await;
    mount_vectors(&server).await;
    let vectors = client(&server).embed(&[&"x".repeat(100_000)]).await.unwrap();
    assert_eq!(vectors, [[8000.0, 0.5]]);
}

#[tokio::test]
async fn other_refusals_are_not_retried() {
    let server = MockServer::start().await;
    on(&server, "POST", EMBEDDINGS, error(400, "invalid model")).await;
    let failure = client(&server).embed(&["x"]).await.unwrap_err();
    assert!(failure.to_string().ends_with("invalid model"), "{failure}");
    assert_eq!(calls(&server, EMBEDDINGS).await, 1);
}

#[tokio::test]
async fn temporary_failures_are_retried_twice() {
    let server = MockServer::start().await;
    once(&server, "POST", EMBEDDINGS, error(429, "slow down").insert_header("retry-after", "0"))
        .await;
    once(&server, "POST", EMBEDDINGS, error(500, "oops")).await;
    mount_vectors(&server).await;
    assert_eq!(client(&server).embed(&["x"]).await.unwrap().len(), 1);

    let server = MockServer::start().await;
    on(&server, "POST", EMBEDDINGS, error(503, "down").insert_header("retry-after", "0")).await;
    assert!(client(&server).embed(&["x"]).await.is_err());
    assert_eq!(calls(&server, EMBEDDINGS).await, 3);
}

#[tokio::test]
async fn answers_use_the_context() {
    let server = MockServer::start().await;
    let reply = json!({"choices": [{"message": {"content": "In [a.md]."}}]});
    on(&server, "POST", CHAT, answer(reply)).await;
    let context = ["[a.md] one".to_owned(), "[b.md] two".to_owned()];
    let answer = client(&server).answer("Where?", &context).await.unwrap();
    assert_eq!(answer, "In [a.md].");

    let request: Value = server.received_requests().await.unwrap()[0].body_json().unwrap();
    assert_eq!(request["model"], "gpt-4o-mini");
    let question = "Context:\n[a.md] one\n\n[b.md] two\n\nQuestion: Where?";
    assert_eq!(request["messages"][1]["content"], question);
}

#[tokio::test]
async fn without_a_key_everything_stays_local() {
    let local = OpenAi::new(http(), "http://127.0.0.1:1", settings(&[]).openai);
    let vectors = local.embed(&["sync engine", ""]).await.unwrap();
    assert_eq!((vectors.len(), vectors[0].len()), (2, 1536));

    let context: Vec<String> = ["a", "b", "c", "d"].map(str::to_owned).to_vec();
    let answer = local.answer("Where?", &context).await.unwrap();
    assert_eq!(answer, "Based on the indexed context:\n\na\n\nb\n\nc");
}
