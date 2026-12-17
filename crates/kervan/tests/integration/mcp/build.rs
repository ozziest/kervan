//! MCP build errors: E063 (no description), E064 (profiles and tools), E065 (tokens).

use kervan::BuildErrors;
use kervan::prelude::*;

use crate::common::schema::users;

/// One failing setup and what its error says.
type Setup = Box<dyn FnOnce(&mut Api<()>)>;

fn build(setup: impl FnOnce(&mut Api<()>)) -> Result<kervan::BuiltApp<()>, BuildErrors> {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.prefix("/api");
    setup(&mut api);
    api.build()
}

fn errors(setup: impl FnOnce(&mut Api<()>)) -> String {
    match build(setup) {
        Ok(_) => panic!("the build passed"),
        Err(errors) => errors.to_string(),
    }
}

async fn verify(_token: String, _state: std::sync::Arc<()>) -> Result<TokenInfo, TokenError> {
    Err(TokenError::Invalid)
}

#[tokio::test]
async fn every_offered_route_needs_a_description() {
    let text = errors(|api| {
        let users = api.resource("users", &users::TABLE);
        users.show();
        users.delete();
        users
            .paginate(PerPage { default: 1, min: 1, max: 1 })
            .mcp("  ");
        api.mcp_profiles(mcp::AUTO, []);
    });
    assert!(text.contains("KERVAN-E063"), "{text}");
    for route in ["GET /api/users/{id}", "DELETE /api/users/{id}", "GET /api/users"] {
        assert!(text.contains(route), "{route}: {text}");
    }
    // A route left out of every profile needs none.
    let built = build(|api| {
        let users = api.resource("users", &users::TABLE);
        users.show().mcp("Shows a user.");
        users.delete();
        api.mcp_profiles(mcp::RESTRICTED, []);
    });
    assert!(built.is_ok());
}

#[tokio::test]
async fn profiles_and_tools_are_checked() {
    const STAFF: McpProfile = McpProfile::new("staff");
    let cases: Vec<(&str, Setup)> = vec![
        (
            "without `api.mcp_profiles",
            Box::new(|api| {
                api.resource("users", &users::TABLE).show().mcp("x");
            }),
        ),
        (
            "does not let DELETE through",
            Box::new(|api| {
                api.resource("users", &users::TABLE)
                    .delete()
                    .mcp(McpTool::new("x").profile(mcp::RESTRICTED));
                api.mcp_profiles(mcp::RESTRICTED, []);
            }),
        ),
        (
            "profile `staff` is not in",
            Box::new(|api| {
                api.resource("users", &users::TABLE)
                    .show()
                    .mcp(McpTool::new("x").profile(STAFF));
                api.mcp_profiles(mcp::RESTRICTED, []);
            }),
        ),
        (
            "two tools are named `same`",
            Box::new(|api| {
                let users = api.resource("users", &users::TABLE);
                users.show().mcp(McpTool::new("x").name("same"));
                users
                    .paginate(PerPage { default: 1, min: 1, max: 1 })
                    .mcp(McpTool::new("y").name("same"));
                api.mcp_profiles(mcp::RESTRICTED, []);
            }),
        ),
        (
            "tool name `a b`",
            Box::new(|api| {
                api.resource("users", &users::TABLE)
                    .show()
                    .mcp(McpTool::new("x").name("a b"));
                api.mcp_profiles(mcp::RESTRICTED, []);
            }),
        ),
        (
            "two profiles have this name",
            Box::new(|api| {
                api.mcp_profiles(mcp::RESTRICTED, [mcp::RESTRICTED]);
            }),
        ),
        (
            "the name is the last segment",
            Box::new(|api| {
                api.mcp_profiles(McpProfile::new("Staff/1"), []);
            }),
        ),
        (
            "exclusion `admin` is not a path",
            Box::new(|api| {
                api.mcp_profiles(McpProfile::new("s").exclude("admin"), []);
            }),
        ),
        (
            "excludes this path",
            Box::new(|api| {
                const S: McpProfile = McpProfile::new("s").exclude("/api/users/*");
                api.resource("users", &users::TABLE)
                    .show()
                    .mcp(McpTool::new("x").profile(S));
                api.mcp_profiles(S, []);
            }),
        ),
    ];
    for (expected, setup) in cases {
        let text = errors(setup);
        assert!(text.contains("KERVAN-E064") && text.contains(expected), "{expected}: {text}");
    }
}

#[tokio::test]
async fn tokens_are_checked() {
    let cases: Vec<(&str, Setup)> = vec![
        (
            "`requires_scope(..)` without `api.mcp_auth",
            Box::new(|api| {
                api.resource("users", &users::TABLE)
                    .show()
                    .mcp(McpTool::new("x").requires_scope("read"));
                api.mcp_profiles(mcp::RESTRICTED, []);
            }),
        ),
        (
            "`requires_scopes(..)` without `api.mcp_auth",
            Box::new(|api| {
                api.mcp_profiles(McpProfile::new("s").requires_scopes(&["read"]), []);
            }),
        ),
        (
            "use https",
            Box::new(|api| {
                api.mcp_profiles(mcp::RESTRICTED, []);
                api.mcp_auth(
                    McpAuth::new("http://api.example.com", verify).authorization_server("https://auth.example.com"),
                );
            }),
        ),
        (
            "no authorization server",
            Box::new(|api| {
                api.mcp_profiles(mcp::RESTRICTED, []);
                api.mcp_auth(McpAuth::new("https://api.example.com", verify));
            }),
        ),
        (
            "without a path",
            Box::new(|api| {
                api.mcp_profiles(mcp::RESTRICTED, []);
                api.mcp_auth(
                    McpAuth::new("https://api.example.com/api", verify).authorization_server("https://a.example"),
                );
            }),
        ),
        (
            "there is no MCP endpoint",
            Box::new(|api| {
                api.mcp_auth(McpAuth::new("https://api.example.com", verify).authorization_server("https://a.example"));
            }),
        ),
    ];
    for (expected, setup) in cases {
        let text = errors(setup);
        assert!(text.contains("KERVAN-E065") && text.contains(expected), "{expected}: {text}");
    }
}

#[tokio::test]
async fn an_mcp_path_taken_by_a_route_is_a_conflict() {
    let text = errors(|api| {
        api.route(route::post("/mcp/restricted"))
            .handler(|_ctx: kervan::RequestCtx<()>| async { Ok(Response::no_content()) });
        api.mcp_profiles(mcp::RESTRICTED, []);
    });
    assert!(text.contains("KERVAN-E030"), "{text}");
}
