use serde_json::{Map, Value, json};

/// A schema without what does not change its meaning, such as titles and the two ways to write
/// "or null".
pub fn normalized(schema: &Value) -> Value {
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
