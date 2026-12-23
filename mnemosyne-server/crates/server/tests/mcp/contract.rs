//! The tool definitions compared with those of the Python release.

use serde_json::{Value, json};

use super::Mcp;
use super::schemas::normalized;

fn python() -> Vec<Value> {
    serde_json::from_str(include_str!("../../../../parity/contracts/mcp_tools.json")).unwrap()
}

/// Descriptions are wrapped at other places.
fn words(text: &Value) -> Vec<&str> {
    text.as_str().unwrap().split_whitespace().collect()
}

#[tokio::test]
async fn every_tool_of_the_python_release_is_unchanged() {
    let listed = Mcp::new().request(None, "tools/list", json!({})).await;
    let mut ours = listed["tools"].as_array().unwrap().clone();
    ours.sort_by_key(|tool| tool["name"].as_str().unwrap().to_owned());
    let theirs = python();
    let names = |tools: &[Value]| tools.iter().map(|tool| tool["name"].clone()).collect::<Vec<_>>();
    assert_eq!(names(&theirs), names(&ours));
    for (theirs, ours) in theirs.iter().zip(&ours) {
        let name = &theirs["name"];
        assert_eq!(words(&theirs["description"]), words(&ours["description"]), "{name}");
        assert_eq!(theirs["outputSchema"], ours["outputSchema"], "results of {name}");
        let arguments = |tool: &Value| {
            let mut schema = normalized(&tool["inputSchema"]);
            let fields = schema.as_object_mut().unwrap();
            fields.entry("properties").or_insert_with(|| json!({}));
            schema
        };
        assert_eq!(arguments(theirs), arguments(ours), "arguments of {name}");
    }
}
