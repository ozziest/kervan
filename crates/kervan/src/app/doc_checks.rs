//! Build checks of the documentation written by hand (`documentation`, `View::document_field`).

use serde_json::Value;

use crate::documentation::{RouteDocument, SecurityScheme};
use crate::error::BuildError;
use crate::schema::Table;
use crate::view::View;

/// KERVAN-E034: a documented field may not be a column of the table, nor be documented twice.
pub(crate) fn documented_fields(at: &str, table: &Table, view: &View) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for field in &view.documented {
        if table.find(field.name).is_some() {
            errors.push(BuildError::new(
                "KERVAN-E034",
                at,
                format!(
                    "view.document_field: `{}` is a column of {}; columns are documented already.",
                    field.name, table.name
                ),
                "document only fields a map adds; remove this call.",
            ));
        }
        if seen.contains(&field.name) {
            errors.push(BuildError::new(
                "KERVAN-E034",
                at,
                format!("view.document_field: `{}` is documented twice.", field.name),
                "remove one of the calls.",
            ));
        }
        seen.push(field.name);
    }
    errors
}

/// KERVAN-E033: documented path parameters are in the path; statuses are HTTP statuses, once each.
pub(crate) fn route_document(at: &str, path: &str, doc: &RouteDocument) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for (name, _) in &doc.path {
        if !path.contains(&format!("{{{name}}}")) {
            errors.push(BuildError::new(
                "KERVAN-E033",
                at,
                format!("RouteDocument.path_param: `{name}` is not a parameter of {path}."),
                "use a `{name}` that is in the route's path, or remove the call.",
            ));
        }
    }
    let mut seen: Vec<u16> = Vec::new();
    for (status, _, _) in &doc.responses {
        if !(100..=599).contains(status) {
            errors.push(BuildError::new(
                "KERVAN-E033",
                at,
                format!("RouteDocument.response: {status} is not an HTTP status."),
                "use a status from 100 to 599.",
            ));
        }
        if seen.contains(status) {
            errors.push(BuildError::new(
                "KERVAN-E033",
                at,
                format!("RouteDocument.response: {status} is documented twice."),
                "describe both cases in one response.",
            ));
        }
        seen.push(*status);
    }
    errors
}

/// KERVAN-E032: one security scheme name, one definition (also against `openapi_base`).
pub(crate) fn security_schemes(used: &[SecurityScheme], base: Option<&Value>) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let defined = base.and_then(|b| b["components"]["securitySchemes"].as_object());
    let mut seen: Vec<&SecurityScheme> = Vec::new();
    let mut reported: Vec<&str> = Vec::new();
    for scheme in used {
        let clash = seen
            .iter()
            .any(|s| s.name == scheme.name && s.definition != scheme.definition)
            || defined
                .and_then(|d| d.get(scheme.name))
                .is_some_and(|d| *d != scheme.definition);
        if clash && !reported.contains(&scheme.name) {
            reported.push(scheme.name);
            errors.push(BuildError::new(
                "KERVAN-E032",
                "security",
                format!("security scheme `{}` has more than one definition.", scheme.name),
                "build the scheme in one function and use it everywhere, or give the schemes different names.",
            ));
        }
        seen.push(scheme);
    }
    errors
}
