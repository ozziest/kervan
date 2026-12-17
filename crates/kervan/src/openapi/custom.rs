//! Custom routes. With `.doc(RouteDocument)` they get a full operation; without it they are
//! listed as `Custom endpoint (<handler>)` (Kervan cannot see what a handler reads or sends).

use serde_json::{Value, json};

use super::registry::Components;
use super::responses::{Errors, json_body};
use super::shape;
use crate::documentation::RouteDocument;
use crate::route::CustomRoute;

pub(crate) fn operation<S: 'static>(
    mut value: Value,
    components: &mut Components,
    errors: &Errors,
    route: &CustomRoute<S>,
) -> Value {
    let Some(doc) = &route.doc else {
        value["summary"] = json!(format!("Custom endpoint ({})", route.handler_name()));
        value["responses"]["default"] = json!({ "description": "Defined by the handler." });
        return value;
    };
    value["summary"] = json!(doc.summary);
    if let Some(description) = &doc.description {
        value["description"] = json!(description);
    }
    path_params(&mut value, components, errors, doc);
    for (name, description, shape) in &doc.query {
        let schema = shape::schema(components, errors, shape).unwrap_or_else(|| json!({}));
        if let Some(list) = value["parameters"].as_array_mut() {
            list.push(
                json!({ "name": name, "in": "query", "required": false, "description": description, "schema": schema }),
            );
        }
    }
    if let Some(schema) = doc
        .body
        .as_ref()
        .and_then(|b| shape::schema(components, errors, b))
    {
        value["requestBody"] = json!({ "required": true, "content": { "application/json": { "schema": schema } } });
    }
    for (status, description, body) in &doc.responses {
        value["responses"][status.to_string()] = match shape::schema(components, errors, body) {
            Some(schema) => json_body(description, schema),
            None => json!({ "description": description }),
        };
    }
    if value["responses"].get("500").is_none() {
        value["responses"]["500"] = errors.error("Internal server error (details are only in the server log).");
    }
    value
}

/// Documented path parameters get their shape; the others stay strings.
fn path_params(value: &mut Value, components: &mut Components, errors: &Errors, doc: &RouteDocument) {
    for (name, shape) in &doc.path {
        let schema = shape::schema(components, errors, shape).unwrap_or_else(|| json!({ "type": "string" }));
        if let Some(list) = value["parameters"].as_array_mut()
            && let Some(param) = list
                .iter_mut()
                .find(|p| p["name"] == *name && p["in"] == "path")
        {
            param["schema"] = schema;
        }
    }
}
