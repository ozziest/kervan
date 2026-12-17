//! Request bodies: the fillable columns, each typed by its column and narrowed by its rules.
//! JSON, form and multipart bodies take the same fields (`form::pick`); form and multipart
//! values arrive as text and are converted by column type.

use serde_json::{Map, Value, json};

use super::input;
use super::registry::Components;
use crate::form::Form;
use crate::schema::Column;

pub(crate) struct Body<'a> {
    pub form: &'a Form,
    /// `required()` columns must be sent (not on patch: its rules see the stored row too).
    pub list_required: bool,
    /// Sentences added to a field's description (`Set by the server ...`).
    pub notes: Vec<(Column, String)>,
    /// Keys that are not columns (`insert().nested(..)` relations), already as schemas.
    pub extra: Map<String, Value>,
}

/// Registers the body schema under `name` and returns the `requestBody` object.
pub(crate) fn request_body(components: &mut Components, name: &str, body: &Body<'_>) -> Value {
    let rules = body.form.rules();
    let mut properties = Map::new();
    for column in body.form.fillable_columns() {
        let mut schema = input::field(*column, rules.map(|r| r.of(*column)).unwrap_or(&[]));
        for (_, note) in body.notes.iter().filter(|(c, _)| c == column) {
            input::describe(&mut schema, note);
        }
        properties.insert(column.name.to_string(), schema);
    }
    for (key, schema) in &body.extra {
        properties.insert(key.clone(), schema.clone());
    }
    let required: Vec<&str> = match (body.list_required, rules) {
        (true, Some(rules)) => rules.required_columns().iter().map(|c| c.name).collect(),
        _ => Vec::new(),
    };
    let mut schema = json!({ "type": "object", "properties": properties });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    if body.form.rejects_unknown() {
        schema["additionalProperties"] = json!(false);
        schema["description"] = json!("Keys that are not listed are refused (400).");
    } else {
        schema["description"] = json!("Keys that are not fillable are dropped.");
    }
    let reference = components.add(name, schema);
    json!({
        // An empty body is an empty form; only `required()` rules make it fail.
        "required": !required.is_empty(),
        "content": {
            "application/json": { "schema": reference },
            "application/x-www-form-urlencoded": { "schema": reference },
            "multipart/form-data": { "schema": reference },
        },
    })
}
