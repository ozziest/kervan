use serde_json::{Map, Value, json};

use super::operation::operation;
use super::registry::Components;
use super::responses::Errors;
use crate::app::Route;

/// The whole document: `base` (your `info`, `servers`, `components`, ...) with the generated
/// `paths` and component schemas on top. Your own component names are never taken.
pub(crate) fn document<S: 'static>(routes: &[Route<S>], base: Option<&Value>) -> Value {
    let mut doc = base
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let reserved: Vec<String> = doc["components"]["schemas"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let mut components = Components::new(reserved);
    let errors = Errors::new(&mut components);

    let mut paths: Map<String, Value> = Map::new();
    let mut ids: Vec<String> = Vec::new();
    for route in routes {
        let id = unique_id(&mut ids, operation_id(route));
        let op = operation(&mut components, &errors, route, id);
        let entry = paths.entry(route.path.clone()).or_insert_with(|| json!({}));
        entry[route.method.as_str().to_ascii_lowercase()] = op;
    }

    doc["openapi"] = json!("3.1.0");
    if doc.get("info").is_none() {
        doc["info"] = json!({ "title": "Kervan", "version": "0.0.0" });
    }
    doc["paths"] = Value::Object(paths);
    if !doc["components"].is_object() {
        doc["components"] = json!({});
    }
    if !doc["components"]["schemas"].is_object() {
        doc["components"]["schemas"] = json!({});
    }
    if let Some(schemas) = doc["components"]["schemas"].as_object_mut() {
        schemas.extend(components.into_schemas());
    }
    // Schemes of documented middlewares; one name, one definition (KERVAN-E032 at build).
    // (Indexing a missing key mutably would insert `null`, so only touch it when needed.)
    let used = super::schemes(routes.iter().flat_map(|r| r.middleware.documentation()));
    if !used.is_empty() {
        if !doc["components"]["securitySchemes"].is_object() {
            doc["components"]["securitySchemes"] = json!({});
        }
        if let Some(defined) = doc["components"]["securitySchemes"].as_object_mut() {
            for scheme in used {
                defined
                    .entry(scheme.name.to_string())
                    .or_insert(scheme.definition);
            }
        }
    }
    doc
}

/// `users.paginate`, `users.posts.insert` under a parent; `-` outside a resource. Also the
/// prefix of the operation's own component names, so it depends only on the route itself.
pub(crate) fn operation_id<S>(route: &Route<S>) -> String {
    if let crate::endpoints::EndpointDef::Custom(custom) = &route.endpoint
        && let Some(id) = &custom.operation_id
    {
        return id.clone();
    }
    let mut parts: Vec<&str> = Vec::new();
    parts.extend(
        route
            .endpoint
            .parents()
            .iter()
            .map(|p| p.segment.trim_matches('/')),
    );
    parts.push(if route.resource.is_empty() { "-" } else { route.resource });
    parts.push(route.endpoint.kind().as_str());
    parts.join(".")
}

/// Operation ids must be unique: a resource may have several custom routes.
fn unique_id(seen: &mut Vec<String>, id: String) -> String {
    let mut candidate = id.clone();
    let mut n = 1;
    while seen.contains(&candidate) {
        n += 1;
        candidate = format!("{id}_{n}");
    }
    seen.push(candidate.clone());
    candidate
}
