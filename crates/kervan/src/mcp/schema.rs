//! A tool's input schema, from the route's OpenAPI operation: the same source as the document,
//! so the two never disagree. Path and query parameters are top-level arguments, the request
//! body is the `body` argument.

use serde_json::{Map, Value, json};

/// How a query argument becomes query string text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding {
    /// A string, number or boolean, as text.
    Plain,
    /// An array, joined with `,` (`style: form, explode: false`).
    Csv,
    /// Any JSON value, serialized (`content: application/json`, e.g. `?q=`).
    Json,
}

/// The input side of one tool.
#[derive(Clone, Debug)]
pub(crate) struct Input {
    pub schema: Value,
    pub path: Vec<String>,
    pub query: Vec<(String, Encoding)>,
    /// `Some(required)` when the route takes a body.
    pub body: Option<bool>,
}

/// `operation` is the route's OpenAPI operation; `free_body`: a custom route without `.doc(..)`
/// that may take any body.
pub(crate) fn input(document: &Value, operation: &Value, free_body: bool) -> Result<Input, String> {
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut input = Input { schema: Value::Null, path: Vec::new(), query: Vec::new(), body: None };
    for param in operation["parameters"].as_array().into_iter().flatten() {
        let name = param["name"].as_str().unwrap_or_default().to_string();
        let place = param["in"].as_str().unwrap_or_default();
        if place != "path" && place != "query" {
            continue;
        }
        if name == "body" {
            return Err(format!("its {place} parameter `body` has the name of the body argument."));
        }
        let (mut schema, encoding) = match param["content"]["application/json"].get("schema") {
            Some(schema) => (schema.clone(), Encoding::Json),
            None if param["schema"]["type"] == "array" => (param["schema"].clone(), Encoding::Csv),
            None => (param["schema"].clone(), Encoding::Plain),
        };
        if let (Some(text), Some(object)) = (param["description"].as_str(), schema.as_object_mut()) {
            object.entry("description").or_insert(json!(text));
        }
        if place == "path" || param["required"] == true {
            required.push(json!(name));
        }
        if place == "path" {
            input.path.push(name.clone());
        } else {
            input.query.push((name.clone(), encoding));
        }
        properties.insert(name, schema);
    }
    let body = &operation["requestBody"];
    if let Some(schema) = body["content"]["application/json"].get("schema") {
        let mut schema = schema.clone();
        if let Some(object) = schema.as_object_mut() {
            object
                .entry("description")
                .or_insert(json!("The request body."));
        }
        properties.insert("body".into(), schema);
        let needed = body["required"] == true;
        if needed {
            required.push(json!("body"));
        }
        input.body = Some(needed);
    } else if free_body {
        properties.insert("body".into(), json!({ "description": "The request body (any JSON value)." }));
        input.body = Some(false);
    }
    let mut schema = json!({
        "type": "object",
        "properties": Value::Object(properties),
        "additionalProperties": false,
    });
    if !required.is_empty() {
        schema["required"] = Value::Array(required);
    }
    let defs = definitions(document, &mut schema);
    if !defs.is_empty() {
        schema["$defs"] = Value::Object(defs);
    }
    input.schema = schema;
    Ok(input)
}

const COMPONENT: &str = "#/components/schemas/";

/// Points `$ref`s at `#/$defs/..` and copies every schema they reach (cycles included) there.
fn definitions(document: &Value, schema: &mut Value) -> Map<String, Value> {
    let mut defs = Map::new();
    let mut queue = Vec::new();
    rewrite(schema, &mut queue);
    while let Some(name) = queue.pop() {
        if defs.contains_key(&name) {
            continue;
        }
        let mut found = document["components"]["schemas"][&name].clone();
        rewrite(&mut found, &mut queue);
        defs.insert(name, found);
    }
    defs
}

fn rewrite(value: &mut Value, queue: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(target)) = map.get_mut("$ref")
                && let Some(name) = target.strip_prefix(COMPONENT).map(str::to_string)
            {
                *target = format!("#/$defs/{name}");
                queue.push(name);
            }
            map.values_mut().for_each(|v| rewrite(v, queue));
        }
        Value::Array(items) => items.iter_mut().for_each(|v| rewrite(v, queue)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_body_and_refs() {
        let document = json!({ "components": { "schemas": {
            "users.insert.body": { "type": "object", "properties": { "friend": { "$ref": "#/components/schemas/User" } } },
            "User": { "type": "object", "properties": { "best": { "$ref": "#/components/schemas/User" } } },
        } } });
        let operation = json!({
            "parameters": [
                { "name": "id", "in": "path", "required": true, "schema": { "type": "integer" } },
                { "name": "with", "in": "query", "schema": { "type": "array" }, "description": "Includes." },
                { "name": "q", "in": "query", "content": { "application/json": { "schema": { "type": "object" } } } },
                { "name": "Accept-Language", "in": "header", "schema": { "type": "string" } },
            ],
            "requestBody": { "required": true, "content": { "application/json": {
                "schema": { "$ref": "#/components/schemas/users.insert.body" } } } },
        });
        let input = input(&document, &operation, false).unwrap();
        assert_eq!(input.path, ["id"]);
        assert_eq!(input.query, [("with".to_string(), Encoding::Csv), ("q".to_string(), Encoding::Json)]);
        assert_eq!(input.body, Some(true));
        let schema = &input.schema;
        assert_eq!(schema["required"], json!(["id", "body"]));
        assert_eq!(schema["properties"]["with"]["description"], "Includes.");
        assert_eq!(schema["properties"]["body"]["$ref"], "#/$defs/users.insert.body");
        assert_eq!(schema["$defs"]["User"]["properties"]["best"]["$ref"], "#/$defs/User");
        assert!(schema["properties"].get("Accept-Language").is_none());
    }

    #[test]
    fn a_parameter_named_body_is_refused() {
        let operation = json!({ "parameters": [{ "name": "body", "in": "query", "schema": {} }] });
        assert!(input(&json!({}), &operation, false).is_err());
    }
}
