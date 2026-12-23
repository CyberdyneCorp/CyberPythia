use axum::body::Body;
use axum::http::Request;
use futures_util::StreamExt;
use serde_json::json;

use super::{Mcp, USER, post};

const PUBLIC: [(&str, &str); 3] = [
    ("APP_ENV", "staging"),
    ("FASTMCP_HTTP_ALLOWED_HOSTS", r#"["mcp.example.ai"]"#),
    ("FASTMCP_HTTP_ALLOWED_ORIGINS", r#"["https://mcp.example.ai"]"#),
];

fn initialize() -> serde_json::Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": { "name": "test", "version": "1" },
    }})
}

#[tokio::test]
async fn a_client_connects_without_a_session() {
    let reply = Mcp::new().send(post(&initialize())).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.headers["content-type"], "application/json");
    assert!(!reply.headers.contains_key("mcp-session-id"));
    let answer: serde_json::Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answer["result"]["serverInfo"]["name"], "Mnemosyne");
    assert!(answer["result"]["instructions"].as_str().unwrap().contains("owner/name"));
}

#[tokio::test]
async fn only_configured_hosts_are_served() {
    let mcp = Mcp::with(&PUBLIC);
    for (host, is_served) in [
        ("mcp.example.ai", true),
        ("localhost:8100", true),
        ("127.0.0.1", true),
        ("evil.example", false),
        ("mcp.example.ai.evil.example", false),
    ] {
        let mut request = post(&initialize());
        request.headers_mut().insert("host", host.parse().unwrap());
        assert_eq!(mcp.send(request).await.status == 200, is_served, "{host}");
    }
}

#[tokio::test]
async fn browsers_may_call_only_from_configured_origins() {
    let status = async |variables: &[(&str, &str)], origin: &str| {
        let mut request = post(&initialize());
        request.headers_mut().insert("origin", origin.parse().unwrap());
        Mcp::with(variables).send(request).await.status.as_u16()
    };
    assert_eq!(status(&PUBLIC, "https://mcp.example.ai").await, 200);
    for origin in ["https://evil.example", "http://localhost:6274", "null"] {
        assert_eq!(status(&PUBLIC, origin).await, 403, "{origin}");
    }
    // The MCP Inspector, during development.
    assert_eq!(status(&[], "http://localhost:6274").await, 200);
    assert_eq!(status(&[], "https://evil.example").await, 403);
}

#[tokio::test]
async fn there_is_no_stream_to_open() {
    let request = Request::get("/mcp")
        .header("host", "localhost")
        .header("accept", "text/event-stream")
        .body(Body::empty());
    assert_eq!(Mcp::new().send(request.unwrap()).await.status, 405);
}

#[tokio::test]
async fn mistakes_in_a_call_are_explained_to_the_agent() {
    let mcp = Mcp::new();
    let fails = async |tool, arguments| mcp.fails(Some(USER), tool, arguments).await;
    assert_eq!(fails("mnemosyne_nothing", json!({})).await, "Unknown tool: 'mnemosyne_nothing'");
    let missing = fails("mnemosyne_get_issue", json!({ "full_name": "a/b" })).await;
    assert_eq!(missing, "invalid arguments: missing field `number`");
    let unknown = fails("mnemosyne_list_repositories", json!({ "page": 1 })).await;
    assert!(unknown.contains("unknown field `page`"), "{unknown}");
    let find = json!({ "query": "a", "limit": "many" });
    let wrong = fails("mnemosyne_find_repositories", find).await;
    assert_eq!(wrong, "invalid arguments: expected an integer");
}

#[tokio::test]
async fn numbers_can_be_sent_as_text() {
    let find = json!({ "query": "a", "limit": "5" });
    assert_eq!(Mcp::new().ok("mnemosyne_find_repositories", find).await, json!([]));
}

#[tokio::test(start_paused = true)]
async fn bodies_must_be_small_and_arrive_in_time() {
    let mcp = Mcp::new();
    let request = |body| {
        let mut request = post(&json!({}));
        *request.body_mut() = body;
        request
    };
    assert_eq!(mcp.send(request(Body::from(vec![b' '; 256 * 1024 + 1]))).await.status, 413);

    // More clients than the memory budget allows, none of which finishes its request.
    let stalled = (0..300).map(|_| {
        let first = futures_util::stream::iter([Ok::<_, std::io::Error>(vec![b' '; 1024])]);
        let body = first.chain(futures_util::stream::pending());
        mcp.send(request(Body::from_stream(body)))
    });
    for reply in futures_util::future::join_all(stalled).await {
        assert_eq!(reply.status, 408);
    }
    assert!(mcp.request(Some(USER), "tools/list", json!({})).await["tools"][0].is_object());
}
