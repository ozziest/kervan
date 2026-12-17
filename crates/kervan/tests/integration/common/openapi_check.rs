//! Checks a generated OpenAPI document against the OpenAPI 3.1 meta-schemas (vendored in
//! `tests/integration/fixtures/oas-3.1`, no network), and checks values against the shapes it declares.
//! Shared by kervan's and golden's tests (`#[path]`), which use different parts of it.
#![allow(dead_code)]

use jsonschema::{Retrieve, Uri, Validator};
use serde_json::{Value, json};

const FIXTURES: [(&str, &str); 4] = [
    ("https://spec.openapis.org/oas/3.1/schema/2022-10-07", include_str!("../fixtures/oas-3.1/schema.json")),
    ("https://spec.openapis.org/oas/3.1/schema-base/2022-10-07", include_str!("../fixtures/oas-3.1/schema-base.json")),
    ("https://spec.openapis.org/oas/3.1/dialect/base", include_str!("../fixtures/oas-3.1/dialect-base.json")),
    ("https://spec.openapis.org/oas/3.1/meta/base", include_str!("../fixtures/oas-3.1/meta-base.json")),
];

/// Serves the vendored files; anything else is an error (no network).
struct Offline;

impl Retrieve for Offline {
    fn retrieve(&self, uri: &Uri<String>) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let wanted = uri.as_str().trim_end_matches('#');
        let (_, text) = FIXTURES
            .iter()
            .find(|(id, _)| *id == wanted)
            .ok_or_else(|| format!("not vendored (no network in tests): {wanted}"))?;
        Ok(serde_json::from_str(text)?)
    }
}

fn fixture(id: &str) -> Value {
    let text = FIXTURES
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, t)| *t)
        .unwrap_or("null");
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// Every message for `doc` against the OpenAPI 3.1 schema with the base dialect (which also
/// checks each Schema Object as JSON Schema 2020-12). Empty means valid.
pub fn openapi_errors(doc: &Value) -> Vec<String> {
    let schema = fixture("https://spec.openapis.org/oas/3.1/schema-base/2022-10-07");
    let validator = match jsonschema::options().with_retriever(Offline).build(&schema) {
        Ok(v) => v,
        Err(e) => return vec![format!("the meta-schema does not compile: {e}")],
    };
    validator
        .iter_errors(doc)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect()
}

/// A validator for `schema` (usually a `$ref` into the document), with the document's
/// `components` reachable and formats (`email`, `date-time`, `uuid`, ...) checked.
pub fn validator(doc: &Value, schema: &Value) -> Validator {
    let root = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "allOf": [schema],
        "components": doc["components"],
    });
    match jsonschema::options()
        .should_validate_formats(true)
        .with_retriever(Offline)
        .build(&root)
    {
        Ok(v) => v,
        Err(e) => panic!("the schema does not compile: {e}\n{schema}"),
    }
}

/// The messages for `value` against `schema`; empty when it fits.
pub fn misfits(doc: &Value, schema: &Value, value: &Value) -> Vec<String> {
    validator(doc, schema)
        .iter_errors(value)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect()
}

/// `paths[template][method]`.
pub fn operation<'a>(doc: &'a Value, method: &str, template: &str) -> &'a Value {
    &doc["paths"][template][method.to_ascii_lowercase()]
}

/// The JSON body schema of a request.
pub fn body_schema<'a>(doc: &'a Value, method: &str, template: &str) -> &'a Value {
    &operation(doc, method, template)["requestBody"]["content"]["application/json"]["schema"]
}

/// The JSON schema of the documented response, `None` when the status is not documented.
pub fn response_schema<'a>(doc: &'a Value, method: &str, template: &str, status: u16) -> Option<&'a Value> {
    let response = operation(doc, method, template)["responses"].get(status.to_string())?;
    Some(
        response
            .get("content")
            .map_or(&Value::Null, |c| &c["application/json"]["schema"]),
    )
}

/// Whether a query value fits the documented parameter: arrays are comma-separated (form,
/// not exploded), `content` parameters are JSON, the rest are scalars of the schema's type.
pub fn param_fits(doc: &Value, method: &str, template: &str, name: &str, raw: &str) -> bool {
    let params = operation(doc, method, template)["parameters"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let Some(param) = params
        .into_iter()
        .find(|p| p["name"] == name && p["in"] == "query")
    else {
        return false; // not documented: the server refuses it
    };
    if let Some(schema) = param
        .get("content")
        .map(|c| &c["application/json"]["schema"])
    {
        return serde_json::from_str::<Value>(raw).is_ok_and(|v| misfits(doc, schema, &v).is_empty());
    }
    let schema = &param["schema"];
    let value = match schema["type"].as_str() {
        Some("array") => Value::from(raw.split(',').map(Value::from).collect::<Vec<_>>()),
        Some("integer") => match raw.parse::<i64>() {
            Ok(n) => Value::from(n),
            Err(_) => return false,
        },
        Some("boolean") => match raw.parse::<bool>() {
            Ok(b) => Value::from(b),
            Err(_) => return false,
        },
        _ => Value::from(raw),
    };
    misfits(doc, schema, &value).is_empty()
}
