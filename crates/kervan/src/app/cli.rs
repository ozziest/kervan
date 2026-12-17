//! `cargo run -- kervan <command>`: the app prints facts about itself and exits.
//!
//! - `kervan routes [--explain "<METHOD> <path>"] [--json]`: the routes and their steps.
//! - `kervan openapi`: the OpenAPI 3.1 document (pretty JSON), e.g. `> openapi.json` for client
//!   generators or a CI diff. Nothing is served.
//! - `kervan search create | reindex <name> | check`: search index management (needs the engine,
//!   so it is handled by `BuiltApp::run` itself).
//! - `kervan inspect [last | last-error | <id>]`: an inspector entry of the running app, as text
//!   (`inspector::client`, also handled by `BuiltApp::run`).
//! - `kervan mcp tools | serve <profile>`: the MCP tools, or one profile over stdio (handled by
//!   `BuiltApp::run`).

use super::explain::RouteInfo;

const USAGE: &str = "usage: kervan routes [--explain \"<METHOD> <path>\"] [--json] | kervan openapi | kervan search create|reindex <name>|check | kervan inspect [last | last-error | <id>] | kervan mcp tools | kervan mcp serve <profile>";

/// `args` are the arguments after `kervan`.
pub(crate) fn run(routes: &[RouteInfo], openapi: &serde_json::Value, args: &[String]) -> Result<String, String> {
    match args.first().map(String::as_str) {
        Some("routes") => {}
        Some("openapi") if args.len() == 1 => {
            return serde_json::to_string_pretty(openapi).map_err(|e| format!("cannot write the document: {e}"));
        }
        Some("openapi") => return Err(format!("`kervan openapi` takes no arguments. {USAGE}")),
        _ => return Err(USAGE.to_string()),
    }
    let mut json = false;
    let mut explain: Option<&str> = None;
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--explain" => explain = Some(rest.next().ok_or_else(|| USAGE.to_string())?),
            other => return Err(format!("unknown argument `{other}`. {USAGE}")),
        }
    }

    let selected: Vec<&RouteInfo> = match explain {
        None => routes.iter().collect(),
        Some(target) => {
            let (method, path) = target
                .split_once(' ')
                .ok_or_else(|| format!("expected \"<METHOD> <path>\", got `{target}`"))?;
            let found: Vec<&RouteInfo> = routes
                .iter()
                .filter(|r| r.method.eq_ignore_ascii_case(method) && r.path == path.trim())
                .collect();
            if found.is_empty() {
                return Err(format!("no route `{target}`. Run `kervan routes` to list them."));
            }
            found
        }
    };

    Ok(match (json, explain.is_some()) {
        (true, _) => serde_json::Value::from(selected.iter().map(|r| r.to_json()).collect::<Vec<_>>()).to_string(),
        (false, true) => selected
            .iter()
            .map(|r| r.explain())
            .collect::<Vec<_>>()
            .join("\n"),
        (false, false) => table(&selected),
    })
}

/// The route list, aligned: `GET     /api/users        users · paginate → kervan::handlers::paginate`
fn table(routes: &[&RouteInfo]) -> String {
    let path_width = routes.iter().map(|r| r.path.len()).max().unwrap_or(0);
    routes
        .iter()
        .map(|r| format!("{:<7} {:<path_width$}  {} · {} → {}", r.method, r.path, r.resource, r.kind, r.handler))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handlers::Step;

    fn route() -> RouteInfo {
        RouteInfo {
            method: "GET".into(),
            path: "/api/users".into(),
            resource: "users",
            kind: "paginate",
            handler: "kervan::handlers::paginate",
            table: "users",
            primary_key: "id, bigint".into(),
            transaction: false,
            steps: vec![Step::new("query.parse", "page")],
        }
    }

    fn run(routes: &[RouteInfo], args: &[String]) -> Result<String, String> {
        super::run(routes, &serde_json::json!({ "openapi": "3.1.0" }), args)
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn lists_explains_and_rejects() {
        let routes = [route()];
        assert_eq!(
            run(&routes, &args(&["routes"])),
            Ok("GET     /api/users  users · paginate → kervan::handlers::paginate".into())
        );
        let explained = run(&routes, &args(&["routes", "--explain", "get /api/users"])).unwrap_or_default();
        assert!(explained.contains("     1  query.parse             page"), "{explained}");
        let json = run(&routes, &args(&["routes", "--json"])).unwrap_or_default();
        assert!(json.starts_with("[{") && json.contains("\"step\":\"query.parse\""), "{json}");
        assert!(run(&routes, &args(&["routes", "--explain", "GET /nope"])).is_err());
        assert!(run(&routes, &args(&["oops"])).is_err());
        assert!(run(&routes, &args(&["routes", "--explain"])).is_err());
    }

    #[test]
    fn prints_the_openapi_document() {
        let printed = run(&[route()], &args(&["openapi"])).unwrap_or_default();
        assert_eq!(printed, "{\n  \"openapi\": \"3.1.0\"\n}");
        assert!(run(&[route()], &args(&["openapi", "--json"])).is_err());
    }
}
