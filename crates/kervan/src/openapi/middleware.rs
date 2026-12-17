//! What `DocumentedMiddleware`s add to an operation: security requirements and the responses
//! they may send instead of the endpoint's. Plain middleware functions add nothing (Kervan cannot
//! see inside them).

use serde_json::{Map, Value, json};

use super::responses::Errors;
use crate::documentation::{MiddlewareDocumentation, SecurityScheme};

/// Adds the documented middlewares of a route to its operation.
pub(crate) fn apply(op: &mut Value, docs: &[&MiddlewareDocumentation], errors: &Errors) {
    let requirements = security(docs);
    if !requirements.is_empty() {
        op["security"] = Value::Array(requirements);
    }
    for doc in docs {
        for response in &doc.responses {
            let status = response.status.to_string();
            if let Some(existing) = op["responses"].get_mut(&status) {
                let text = existing["description"].as_str().unwrap_or("").to_string();
                existing["description"] = Value::from(
                    format!("{text} {}", response.description)
                        .trim()
                        .to_string(),
                );
                continue;
            }
            let mut value = errors.error(&response.description);
            for (name, description, schema) in &response.headers {
                value["headers"][name] = json!({ "description": description, "schema": schema });
            }
            op["responses"][status] = value;
        }
    }
}

/// Each middleware's schemes are alternatives (OR); every documented middleware applies (AND).
/// OpenAPI says it as a list of alternatives, so this is their product. An optional middleware
/// (`auth::optional`) adds "none of them" as one more alternative: `{}` in the list.
fn security(docs: &[&MiddlewareDocumentation]) -> Vec<Value> {
    let documented: Vec<_> = docs.iter().filter(|d| !d.security.is_empty()).collect();
    if documented.is_empty() {
        return Vec::new();
    }
    let mut combinations: Vec<Map<String, Value>> = vec![Map::new()];
    for doc in documented {
        let mut next = Vec::new();
        for combination in &combinations {
            for scheme in &doc.security {
                let mut with = combination.clone();
                with.insert(scheme.name.to_string(), json!([]));
                next.push(with);
            }
            if doc.security_optional {
                next.push(combination.clone());
            }
        }
        combinations = next;
    }
    let mut out: Vec<Value> = Vec::new();
    for c in combinations.into_iter().map(Value::Object) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Every scheme the documented middlewares use, once, in order of first use.
pub(crate) fn schemes<'a>(docs: impl IntoIterator<Item = &'a MiddlewareDocumentation>) -> Vec<SecurityScheme> {
    let mut out: Vec<SecurityScheme> = Vec::new();
    for doc in docs {
        for scheme in &doc.security {
            if !out.contains(scheme) {
                out.push(scheme.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(names: &[&'static str], optional: bool) -> MiddlewareDocumentation {
        MiddlewareDocumentation {
            security: names.iter().map(|n| SecurityScheme::bearer(n)).collect(),
            security_optional: optional,
            responses: Vec::new(),
        }
    }

    #[test]
    fn required_schemes_are_alternatives_and_middlewares_all_apply() {
        assert_eq!(security(&[&doc(&["a", "b"], false)]), [json!({"a": []}), json!({"b": []})]);
        assert_eq!(security(&[&doc(&["a"], false), &doc(&["k"], false)]), [json!({"a": [], "k": []})]);
        assert!(security(&[]).is_empty());
    }

    #[test]
    fn an_optional_sign_in_adds_the_empty_alternative() {
        assert_eq!(security(&[&doc(&["auth"], true)]), [json!({"auth": []}), json!({})]);
        // with a required one too, the optional one may be left out, the required one may not
        assert_eq!(
            security(&[&doc(&["admin"], false), &doc(&["auth"], true)]),
            [json!({"admin": [], "auth": []}), json!({"admin": []})]
        );
    }
}
