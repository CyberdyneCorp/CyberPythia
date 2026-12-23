use mnemosyne_core::domain::entities::{Issue, Repository};
use mnemosyne_core::testing::{issue, repository};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Mcp, USER};

async fn tools(mcp: &Mcp) -> Vec<Value> {
    mcp.request(None, "tools/list", json!({})).await["tools"].as_array().unwrap().clone()
}

/// Valid arguments for any tool.
fn arguments(tool: &Value, repository: &Repository) -> Value {
    let organization = repository.full_name.owner();
    let required = tool["inputSchema"]["required"].as_array().into_iter().flatten();
    let arguments = required.map(|name| {
        let value = match name.as_str().unwrap() {
            "full_name" => json!(repository.full_name),
            "full_names" => json!([repository.full_name]),
            "organization" => json!(organization),
            "number" => json!(1),
            "memory_id" => json!(Uuid::new_v4()),
            _ => json!("text"),
        };
        (name.as_str().unwrap().to_owned(), value)
    });
    Value::Object(arguments.collect())
}

#[tokio::test]
async fn every_tool_refuses_callers_without_access() {
    let mcp = Mcp::new();
    let repo = mcp.add(repository("cyberdyne/a"));
    let tools = tools(&mcp).await;
    assert_eq!(tools.len(), 62);
    for tool in &tools {
        let (name, arguments) = (tool["name"].as_str().unwrap(), arguments(tool, &repo));
        for (token, message) in [
            (None, "unauthenticated: missing bearer token"),
            (Some("bogus"), "unauthenticated: invalid token"),
            (Some("unentitled"), "missing_entitlement: caller lacks the 'mnemosyne' entitlement"),
        ] {
            assert_eq!(mcp.fails(token, name, arguments.clone()).await, message, "{name}");
        }
    }
}

#[tokio::test]
async fn no_tool_reveals_a_repository_of_another_organization() {
    let mcp = Mcp::new();
    let hidden = mcp.add(repository("acme/hidden"));
    let secret = Issue { title: "text secret".to_owned(), ..issue(hidden.id, 1) };
    mcp.test.store.tables().issues.push(secret);
    for tool in tools(&mcp).await {
        let name = tool["name"].as_str().unwrap();
        let result = mcp.call(Some("cyberdyne-only"), name, arguments(&tool, &hidden)).await;
        let text = result.to_string();
        assert!(!text.contains("secret"), "{name}: {text}");
        let takes_repository = tool["inputSchema"]["properties"]["full_name"].is_object()
            && tool["inputSchema"]["required"].to_string().contains("full_name");
        if takes_repository {
            assert!(text.contains("unknown_repository"), "{name}: {text}");
        }
    }
    let everything = mcp.ok("mnemosyne_list_repositories", json!({})).await;
    assert_eq!(everything[0]["full_name"], "acme/hidden");
    let nothing = mcp.call(Some("cyberdyne-only"), "mnemosyne_list_repositories", json!({})).await;
    assert_eq!(nothing["structuredContent"], json!({ "result": [] }));
}

#[tokio::test]
async fn denied_calls_are_recorded() {
    let mcp = Mcp::new();
    let list = "mnemosyne_list_repositories";
    mcp.fails(None, list, json!({})).await;
    mcp.fails(Some("bogus"), list, json!({})).await;
    mcp.fails(Some("unentitled"), list, json!({})).await;
    mcp.fails(Some("read-only"), "mnemosyne_forget", json!({ "memory_id": "x" })).await;
    let tables = mcp.test.store.tables();
    let recorded: Vec<_> = tables
        .audit
        .iter()
        .map(|entry| (entry.operation.as_str(), entry.subject.as_str(), entry.outcome.as_str()))
        .collect();
    let expected = [
        ("mcp.auth", "anonymous", "denied"),
        ("mcp.access", "unentitled-1", "denied"),
        ("mcp.write", "read-only-1", "denied"),
    ];
    assert_eq!(recorded, expected);
}

#[tokio::test]
async fn an_unreachable_identity_provider_is_not_an_invalid_token() {
    let mcp = Mcp::new();
    let message = mcp.fails(Some("auth-down"), "mnemosyne_list_repositories", json!({})).await;
    assert_eq!(message, "auth_unavailable: authentication service unreachable");
    assert!(mcp.test.store.tables().audit.is_empty());
}

#[tokio::test]
async fn read_only_credentials_can_recall_but_not_remember_or_forget() {
    let mcp = Mcp::new();
    mcp.add(repository("cyberdyne/a"));
    let note = json!({ "full_name": "cyberdyne/a", "content": "note" });
    let memory = mcp.ok("mnemosyne_remember", note.clone()).await;
    let forget = json!({ "memory_id": memory["id"] });
    let forbidden = "forbidden: read-only credentials cannot modify data";
    let read_only = Some("read-only");
    assert_eq!(mcp.fails(read_only, "mnemosyne_remember", note).await, forbidden);
    assert_eq!(mcp.fails(read_only, "mnemosyne_forget", forget.clone()).await, forbidden);
    assert_eq!(mcp.test.store.tables().memories.len(), 1);
    let recall = json!({ "full_name": "cyberdyne/a" });
    let recalled = mcp.call(read_only, "mnemosyne_recall", recall).await;
    assert_eq!(recalled["structuredContent"]["memories"][0]["content"], "note");
    let result = mcp.call(Some(USER), "mnemosyne_forget", forget).await;
    assert_eq!(result["structuredContent"], json!({ "deleted": true }));
}
