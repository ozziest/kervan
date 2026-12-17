//! Build time: which routes each profile offers, as which tools. Every problem is a
//! `BuildError` (`KERVAN-E063` a missing description, `KERVAN-E064` the rest).

use std::sync::Arc;

use axum::http::Method;
use serde_json::{Value, json};

use super::McpProfile;
use super::schema::{self, Input};
use super::tool::{McpSetting, McpTool};
use crate::app::Route;
use crate::endpoints::EndpointDef;
use crate::error::BuildError;

/// One tool: a route, its description and its input.
#[derive(Debug)]
pub(crate) struct Tool {
    pub name: String,
    pub description: String,
    pub method: Method,
    /// The route path, `/api/users/{id}`.
    pub path: String,
    pub input: Input,
    /// `McpTool::requires_scope`.
    pub scopes: Vec<String>,
}

impl Tool {
    /// The `tools/list` entry.
    pub(crate) fn listing(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input.schema,
            "annotations": annotations(&self.method),
        })
    }
}

/// Hints from the method the route was written with. Reading changes nothing; `DELETE`, `PUT`
/// and `PATCH` change what exists (destructive); `PUT` and `DELETE` are idempotent in HTTP. The
/// world is closed: the app's own data.
fn annotations(method: &Method) -> Value {
    let read = *method == Method::GET;
    let mut hints = json!({ "readOnlyHint": read, "openWorldHint": false });
    if !read {
        hints["destructiveHint"] = json!(*method != Method::POST);
        hints["idempotentHint"] = json!(*method == Method::PUT || *method == Method::DELETE);
    }
    hints
}

/// One MCP endpoint.
#[derive(Debug)]
pub(crate) struct Endpoint {
    pub profile: McpProfile,
    /// `{prefix}/mcp/{name}`.
    pub path: String,
    pub tools: Vec<Arc<Tool>>,
}

impl Endpoint {
    pub(crate) fn tool(&self, name: &str) -> Option<&Arc<Tool>> {
        self.tools.iter().find(|t| t.name == name)
    }

    /// The profile's scopes and the tool's, once each.
    pub(crate) fn scopes_of(&self, tool: &Tool) -> Vec<String> {
        let mut out: Vec<String> = self.profile.scopes.iter().map(|s| s.to_string()).collect();
        for scope in &tool.scopes {
            if !out.contains(scope) {
                out.push(scope.clone());
            }
        }
        out
    }
}

pub(crate) fn endpoint_path(prefix: &str, profile: &McpProfile) -> String {
    format!("{prefix}/mcp/{}", profile.name)
}

pub(crate) fn build<S: 'static>(
    routes: &[Route<S>],
    document: &Value,
    profiles: &[McpProfile],
    prefix: &str,
    auth: bool,
) -> (Vec<Endpoint>, Vec<BuildError>) {
    let mut errors = profile_errors(profiles, auth);
    let mut endpoints: Vec<Endpoint> = profiles
        .iter()
        .map(|p| Endpoint { profile: *p, path: endpoint_path(prefix, p), tools: Vec::new() })
        .collect();
    let mut undescribed = Vec::new();
    for route in routes {
        let at = format!("{} {}", route.method, route.path);
        let setting = route.endpoint.mcp();
        if kervan_own(&route.endpoint) || matches!(setting, McpSetting::Off) {
            continue;
        }
        let tool = match setting {
            McpSetting::Tool(tool) => Some(tool),
            _ => None,
        };
        if tool.is_some() && profiles.is_empty() {
            errors.push(e064(
                &at,
                "`.mcp(..)` without `api.mcp_profiles(..)`: no endpoint offers it.",
                "add `api.mcp_profiles(..)`, or remove `.mcp(..)`.",
            ));
            continue;
        }
        let chosen = choose(route, tool, profiles, &at, &mut errors);
        if chosen.is_empty() {
            continue;
        }
        let Some(tool) = tool.filter(|t| !t.description.trim().is_empty()) else {
            undescribed.push(at);
            continue;
        };
        if !tool.scopes.is_empty() && !auth {
            errors.push(e065(
                &at,
                "`requires_scope(..)` without `api.mcp_auth(..)`: there is no token to read scopes from.",
            ));
        }
        let built = match make_tool(route, tool, document) {
            Ok(built) => Arc::new(built),
            Err(why) => {
                errors.push(e064(&at, why, "rename the parameter, or give the tool a route without it."));
                continue;
            }
        };
        for index in chosen {
            endpoints[index].tools.push(Arc::clone(&built));
        }
    }
    if !undescribed.is_empty() {
        errors.push(BuildError::new(
            "KERVAN-E063",
            "mcp",
            format!(
                "these routes are MCP tools without a description, and the model chooses tools by it: {}.",
                undescribed.join(", ")
            ),
            "add `.mcp(\"<what it does, and what it does not>\")` to each, or `.no_mcp()` to leave it out.",
        ));
    }
    for endpoint in &endpoints {
        let mut seen: Vec<&str> = Vec::new();
        for tool in &endpoint.tools {
            if seen.contains(&tool.name.as_str()) {
                errors.push(e064(
                    &format!("mcp profile {}", endpoint.profile.name),
                    format!("two tools are named `{}`.", tool.name),
                    "give one of them another name with `McpTool::new(..).name(..)`.",
                ));
            }
            seen.push(&tool.name);
        }
    }
    (endpoints, errors)
}

/// The profiles that offer this route (indexes into `profiles`).
fn choose<S>(
    route: &Route<S>,
    tool: Option<&McpTool>,
    profiles: &[McpProfile],
    at: &str,
    errors: &mut Vec<BuildError>,
) -> Vec<usize> {
    let fits = |p: &McpProfile| p.allows(&route.method) && !p.excluded(&route.path);
    let mut chosen: Vec<usize> = Vec::new();
    if let Some(tool) = tool {
        // No profile named: the default one, within its limits (a route it does not let
        // through is simply not offered there).
        if tool.profiles.is_empty() && profiles.first().is_some_and(fits) {
            chosen.push(0);
        }
        // A profile named on the route must take it: anything else is a mistake.
        for wanted in &tool.profiles {
            let Some(index) = profiles.iter().position(|p| p.name == wanted.name) else {
                errors.push(e064(
                    at,
                    format!("profile `{}` is not in `api.mcp_profiles(..)`.", wanted.name),
                    "add it there, or name a registered profile.",
                ));
                continue;
            };
            let profile = &profiles[index];
            if !profile.allows(&route.method) {
                errors.push(e064(
                    at,
                    format!("profile `{}` does not let {} through.", profile.name, route.method),
                    "offer the route in a profile that does, or add the method to the profile.",
                ));
            } else if profile.excluded(&route.path) {
                errors.push(e064(
                    at,
                    format!("profile `{}` excludes this path.", profile.name),
                    "remove the exclusion, or do not name the profile here.",
                ));
            } else if !chosen.contains(&index) {
                chosen.push(index);
            }
        }
    }
    for (index, profile) in profiles.iter().enumerate() {
        if profile.all_routes && fits(profile) && !chosen.contains(&index) {
            chosen.push(index);
        }
    }
    chosen
}

fn make_tool<S: 'static>(route: &Route<S>, tool: &McpTool, document: &Value) -> Result<Tool, String> {
    let name = tool
        .name
        .map(str::to_string)
        .unwrap_or_else(|| default_name(&route.method, &route.path));
    if name.is_empty()
        || name.len() > 128
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
    {
        return Err(format!("tool name `{name}`: 1 to 128 letters, digits, `_`, `-` or `.`."));
    }
    let operation = &document["paths"][&route.path][route.method.as_str().to_ascii_lowercase()];
    let free_body = matches!(&route.endpoint, EndpointDef::Custom(c) if c.doc.is_none())
        && route.method != Method::GET
        && route.method != Method::DELETE;
    let input = schema::input(document, operation, free_body)?;
    Ok(Tool {
        name,
        description: tool.description.trim().to_string(),
        method: route.method.clone(),
        path: route.path.clone(),
        input,
        scopes: tool.scopes.iter().map(|s| s.to_string()).collect(),
    })
}

/// `GET /api/users/{id}` → `get_api_users_id`.
pub(crate) fn default_name(method: &Method, path: &str) -> String {
    let mut out = method.as_str().to_ascii_lowercase();
    for segment in path.split('/').filter(|s| !s.is_empty()) {
        let segment: String = segment
            .chars()
            .filter(|c| !"{}".contains(*c))
            .map(|c| if c.is_ascii_alphanumeric() || "_-.".contains(c) { c } else { '_' })
            .collect();
        out.push('_');
        out.push_str(&segment);
    }
    out
}

/// The OpenAPI document, the docs page and the route list are Kervan's, never tools.
fn kervan_own<S: 'static>(endpoint: &EndpointDef<S>) -> bool {
    matches!(endpoint, EndpointDef::Custom(c) if c.handler_name().starts_with("kervan::"))
}

fn profile_errors(profiles: &[McpProfile], auth: bool) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for (i, profile) in profiles.iter().enumerate() {
        let at = format!("mcp profile {}", profile.name);
        let valid = !profile.name.is_empty()
            && profile
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !valid {
            errors.push(e064(
                &at,
                "the name is the last segment of the endpoint URL.",
                "use lowercase letters, digits, `_` and `-`.",
            ));
        }
        if profiles[..i].iter().any(|p| p.name == profile.name) {
            errors.push(e064(&at, "two profiles have this name.", "give each profile its own name."));
        }
        if profile.methods.is_empty() {
            errors.push(e064(
                &at,
                "the profile lets no method through.",
                "list at least one method in `.methods(..)`.",
            ));
        }
        for pattern in profile.excludes() {
            if !pattern.starts_with('/') {
                errors.push(e064(
                    &at,
                    format!("exclusion `{pattern}` is not a path."),
                    "write the path as `kervan routes` prints it, e.g. `/api/admin/*`.",
                ));
            }
        }
        if !profile.scopes.is_empty() && !auth {
            errors.push(e065(
                &at,
                "`requires_scopes(..)` without `api.mcp_auth(..)`: there is no token to read scopes from.",
            ));
        }
    }
    errors
}

fn e064(at: &str, message: impl Into<String>, fix: &str) -> BuildError {
    BuildError::new("KERVAN-E064", at, message, fix)
}

pub(crate) fn e065(at: &str, message: impl Into<String>) -> BuildError {
    BuildError::new(
        "KERVAN-E065",
        at,
        message,
        "add `api.mcp_auth(McpAuth::new(..))` with valid URLs, or remove the scope.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(default_name(&Method::GET, "/api/users/{id}"), "get_api_users_id");
        assert_eq!(
            default_name(&Method::DELETE, "/users/{user_id}/posts/{id}/force"),
            "delete_users_user_id_posts_id_force"
        );
    }

    #[test]
    fn hints() {
        assert_eq!(annotations(&Method::GET), json!({ "readOnlyHint": true, "openWorldHint": false }));
        assert_eq!(annotations(&Method::POST)["destructiveHint"], false);
        assert_eq!(annotations(&Method::DELETE)["idempotentHint"], true);
        assert_eq!(annotations(&Method::PATCH)["destructiveHint"], true);
    }
}
