//! The OpenAPI document compared with the one of the Python release.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{Api, NO_TOKEN};

const METHODS: [&str; 4] = ["get", "post", "patch", "delete"];

fn python() -> Value {
    serde_json::from_str(include_str!("../../../../parity/contracts/openapi.json")).unwrap()
}

/// `GET /path` to its operation.
fn operations(document: &Value) -> BTreeMap<String, Value> {
    let paths = document["paths"].as_object().unwrap();
    let operations = paths.iter().flat_map(|(path, item)| {
        METHODS
            .iter()
            .filter_map(move |method| Some((format!("{method} {path}"), item.get(method)?.clone())))
    });
    operations.collect()
}

/// A schema without what does not change its meaning, such as titles and the two ways to write
/// "or null".
fn normalized(schema: &Value) -> Value {
    let Some(schema) = schema.as_object() else { return schema.clone() };
    let mut result = Map::new();
    for (key, value) in schema {
        match key.as_str() {
            "title" | "description" | "propertyNames" => {}
            "format" if value.as_str().is_some_and(|format| format.starts_with("int")) => {}
            "format" if value == "double" => {}
            "additionalProperties" if value == true => {}
            "minimum" if value == 0 => {} // Counts are unsigned.
            "minimum" | "maximum" => {
                result.insert(key.clone(), json!(value.as_f64()));
            }
            "properties" => {
                let fields = value.as_object().unwrap().iter();
                let fields = fields.map(|(name, field)| (name.clone(), normalized(field)));
                result.insert(key.clone(), Value::Object(fields.collect()));
            }
            "items" | "additionalProperties" => {
                result.insert(key.clone(), normalized(value));
            }
            "anyOf" | "oneOf" => {
                let choices = value.as_array().unwrap();
                let mut others = choices.iter().filter(|choice| choice["type"] != "null");
                let choice = normalized(others.next().unwrap());
                assert!(others.next().is_none(), "only optional values are expected");
                result.extend(choice.as_object().unwrap().clone());
                result.insert("nullable".to_owned(), json!(true));
            }
            "type" if value.is_array() => {
                let types = value.as_array().unwrap();
                let named = types.iter().find(|name| *name != "null").unwrap();
                result.insert("type".to_owned(), named.clone());
                result.insert("nullable".to_owned(), json!(true));
            }
            "$ref" => {
                let name = value.as_str().unwrap().trim_end_matches('_');
                result.insert(key.clone(), json!(name));
            }
            _ => {
                result.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(result)
}

fn parameters(operation: &Value) -> BTreeMap<String, (bool, Value)> {
    let parameters = operation["parameters"].as_array().into_iter().flatten();
    parameters
        .map(|parameter| {
            let name = format!("{} {}", parameter["in"], parameter["name"]);
            (name, (parameter["required"] == true, normalized(&parameter["schema"])))
        })
        .collect()
}

fn body(message: &Value) -> Value {
    normalized(&message["content"]["application/json"]["schema"])
}

/// Successful responses by status.
fn responses(operation: &Value) -> BTreeMap<String, Value> {
    let responses = operation["responses"].as_object().unwrap().iter();
    let successful = responses.filter(|(status, _)| !["422", "default"].contains(&status.as_str()));
    successful.map(|(status, response)| (status.clone(), body(response))).collect()
}

#[tokio::test]
async fn every_operation_of_the_python_release_is_unchanged() {
    let ours = Api::new().get(NO_TOKEN, "/openapi.json").await.ok(200);
    let (theirs, ours) = (operations(&python()), operations(&ours));
    assert_eq!(theirs.keys().collect::<Vec<_>>(), ours.keys().collect::<Vec<_>>());
    for (name, theirs) in &theirs {
        let ours = &ours[name];
        for field in ["operationId", "tags", "security"] {
            assert_eq!(theirs[field], ours[field], "{field} of {name}");
        }
        assert_eq!(parameters(theirs), parameters(ours), "parameters of {name}");
        assert_eq!(body(&theirs["requestBody"]), body(&ours["requestBody"]), "body of {name}");
        // The Python document says 200 for redirects, and says nothing about most reports.
        if name.contains("/app/manifest-callback") || name.contains("/app/setup") {
            assert!(ours["responses"]["303"].is_object());
            continue;
        }
        let ours = responses(ours);
        for (status, theirs) in responses(theirs) {
            let ours = ours.get(&status).unwrap_or_else(|| panic!("{name} answers {status}"));
            let is_described = theirs.as_object().is_some_and(|schema| schema.contains_key("$ref"))
                || theirs["items"].get("$ref").is_some();
            if is_described {
                assert_eq!(&theirs, ours, "response {status} of {name}");
            }
        }
    }
}

#[tokio::test]
async fn every_schema_of_the_python_release_is_unchanged() {
    let ours = Api::new().get(NO_TOKEN, "/openapi.json").await.ok(200);
    let theirs = python();
    for (name, theirs) in theirs["components"]["schemas"].as_object().unwrap() {
        if name.ends_with("ValidationError") {
            continue; // Never sent: errors have their own format.
        }
        let name = name.trim_end_matches('_');
        let ours = &ours["components"]["schemas"][name];
        assert!(ours.is_object(), "{name} is missing");
        let (mut theirs, mut ours) = (normalized(theirs), normalized(&flattened(ours)));
        let required = |schema: &mut Value| {
            let required = schema.as_object_mut().unwrap().remove("required");
            let names = required.map(|names| serde_json::from_value::<Vec<String>>(names).unwrap());
            let mut names = names.unwrap_or_default();
            names.sort();
            names
        };
        let (their_required, our_required) = (required(&mut theirs), required(&mut ours));
        if !name.ends_with("Request") {
            // A default says nothing about a field that is always sent.
            for field in theirs["properties"].as_object_mut().unwrap().values_mut() {
                field.as_object_mut().unwrap().remove("default");
            }
        }
        assert_eq!(theirs, ours, "{name}");
        if name.ends_with("Request") {
            assert_eq!(their_required, our_required, "{name}");
        } else {
            // Fields that can be null are always sent, but no longer listed as required.
            let optional = |field: &String| ours["properties"][field]["nullable"] == true;
            assert!(their_required.iter().all(|f| our_required.contains(f) || optional(f)));
        }
    }
}

/// Merge the parts of a composed schema. The parts have a comparison of their own.
fn flattened(schema: &Value) -> Value {
    let Some(parts) = schema["allOf"].as_array() else { return schema.clone() };
    let mut properties = Map::new();
    let mut required = Vec::new();
    for part in parts {
        let part = match part["$ref"].as_str() {
            Some(reference) => {
                let name = reference.rsplit('/').next().unwrap();
                python()["components"]["schemas"][name].clone()
            }
            None => part.clone(),
        };
        properties.extend(part["properties"].as_object().unwrap().clone());
        required.extend(part["required"].as_array().unwrap().clone());
    }
    json!({ "type": "object", "properties": properties, "required": required })
}

#[tokio::test]
async fn every_reference_leads_to_a_schema() {
    fn references(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                found.extend(fields.get("$ref").and_then(Value::as_str).map(str::to_owned));
                fields.values().for_each(|value| references(value, found));
            }
            Value::Array(items) => items.iter().for_each(|value| references(value, found)),
            _ => {}
        }
    }
    let document = Api::new().get(NO_TOKEN, "/openapi.json").await.ok(200);
    let mut found = Vec::new();
    references(&document, &mut found);
    assert!(!found.is_empty());
    for reference in found {
        let target = document.pointer(reference.trim_start_matches('#'));
        assert!(target.is_some(), "{reference} leads nowhere");
    }
}
