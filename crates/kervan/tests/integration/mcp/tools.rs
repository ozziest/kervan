//! Tool calls are HTTP requests: same answers, same middlewares, the profile's limits.

use kervan::prelude::*;
use serde_json::json;

use super::{Ctx, app, names, result, seed, text, users};
use crate::common::each_backend;
use crate::common::schema::ddl;

const CAUTIOUS: &str = "/api/mcp/cautious";

#[tokio::test]
async fn a_tool_call_answers_what_the_http_request_answers() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            users(api);
            api.mcp_profiles(mcp::CAUTIOUS, []);
        });
        let client = app.test_client();
        seed(&client).await;

        let http = client.get("/api/users/1").await;
        let tool = client
            .mcp_call(CAUTIOUS, "get_api_users_id", json!({ "id": 1 }))
            .await;
        assert_eq!(tool.status, 200, "[{}] {}", t.name, tool.text);
        assert_eq!(result(&tool)["isError"], false);
        assert_eq!(result(&tool)["structuredContent"], http.body, "[{}]", t.name);
        assert_eq!(text(&tool), http.text);

        let http = client.get("/api/users?page=2&per_page=1").await;
        let tool = client
            .mcp_call(CAUTIOUS, "get_api_users", json!({ "page": 2, "per_page": 1 }))
            .await;
        assert_eq!(result(&tool)["structuredContent"], http.body, "[{}]", t.name);

        // An error is the route's error, with its status, for the model to read.
        let http = client.get("/api/users/99").await;
        let tool = client
            .mcp_call(CAUTIOUS, "get_api_users_id", json!({ "id": 99 }))
            .await;
        assert_eq!(result(&tool)["isError"], true);
        assert_eq!(text(&tool), format!("HTTP 404 Not Found\n{}", http.text), "[{}]", t.name);

        // A body goes to the route as JSON; its rules run.
        let tool = client
            .mcp_call(CAUTIOUS, "post_api_users", json!({ "body": { "email": "grace@example.com", "name": "Grace" } }))
            .await;
        assert_eq!(result(&tool)["isError"], false, "[{}] {}", t.name, tool.text);
        assert_eq!(result(&tool)["structuredContent"]["name"], "Grace");
        assert_eq!(t.count("users").await, 3);
        let http = client
            .post("/api/users", json!({ "name": "No email" }))
            .await;
        let tool = client
            .mcp_call(CAUTIOUS, "post_api_users", json!({ "body": { "name": "No email" } }))
            .await;
        assert!(http.status >= 400);
        assert_eq!(text(&tool), format!("HTTP {} {}\n{}", http.status, reason(http.status), http.text));
        t
    })
    .await;
}

fn reason(status: u16) -> &'static str {
    StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .unwrap_or("")
}

#[tokio::test]
async fn a_profile_offers_only_the_methods_it_lets_through() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            users(api);
            api.mcp_profiles(mcp::CAUTIOUS, [mcp::RESTRICTED, mcp::AUTO]);
        });
        let client = app.test_client();
        seed(&client).await;

        let list = |path: &'static str| {
            let client = client.clone();
            async move { names(&client.mcp_request(path, "tools/list", json!({})).await) }
        };
        assert_eq!(list("/api/mcp/restricted").await, ["get_api_users", "get_api_users_id"]);
        assert_eq!(list(CAUTIOUS).await, ["get_api_users", "get_api_users_id", "post_api_users"]);
        assert_eq!(list("/api/mcp/auto").await.len(), 5);

        // Not offered means not callable.
        let r = client
            .mcp_call(CAUTIOUS, "delete_api_users_id", json!({ "id": 1 }))
            .await;
        assert_eq!((r.status, r.body["error"]["code"].as_i64()), (400, Some(-32602)));
        assert_eq!(t.count("users").await, 2, "[{}] nothing was deleted", t.name);

        let r = client
            .mcp_call("/api/mcp/auto", "delete_api_users_id", json!({ "id": 1 }))
            .await;
        assert_eq!(result(&r)["isError"], false, "[{}] {}", t.name, r.text);
        assert_eq!(t.count("users").await, 1);
        t
    })
    .await;
}

#[tokio::test]
async fn the_listing_carries_the_schema_and_the_hints() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            users(api);
            api.mcp_profiles(mcp::AUTO, []);
        });
        let list = app
            .test_client()
            .mcp_request("/api/mcp/auto", "tools/list", json!({}))
            .await;
        let tools = result(&list)["tools"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let tool = |name: &str| {
            tools
                .iter()
                .find(|t| t["name"] == name)
                .cloned()
                .unwrap_or_default()
        };

        let show = tool("get_api_users_id");
        assert_eq!(show["description"], "Shows one user by id.");
        assert_eq!(show["inputSchema"]["required"], json!(["id"]));
        assert_eq!(show["inputSchema"]["additionalProperties"], false);
        assert_eq!(show["annotations"]["readOnlyHint"], true);

        let insert = tool("post_api_users");
        // Required exactly when the OpenAPI document says the body is.
        let document = app.openapi();
        let needed = document["paths"]["/api/users"]["post"]["requestBody"]["required"] == true;
        assert_eq!(insert["inputSchema"]["required"] == json!(["body"]), needed);
        let body = &insert["inputSchema"]["properties"]["body"]["$ref"];
        let name = body
            .as_str()
            .unwrap_or_default()
            .trim_start_matches("#/$defs/");
        assert!(insert["inputSchema"]["$defs"][name]["properties"]["email"].is_object(), "{insert}");
        assert_eq!(insert["annotations"]["destructiveHint"], false);
        assert_eq!(tool("delete_api_users_id")["annotations"]["destructiveHint"], true);
        assert_eq!(result(&list)["resultType"], "complete");
        t
    })
    .await;
}

#[tokio::test]
async fn bad_arguments_are_a_tool_error_and_never_reach_the_route() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            users(api);
            api.mcp_profiles(mcp::AUTO, []);
        });
        let client = app.test_client();
        seed(&client).await;
        for (args, why) in [
            (json!({}), "missing argument `id`."),
            (json!({ "id": { "x": 1 } }), "`id` must be a string, number or boolean."),
            (json!({ "id": 1, "admin": true }), "unknown argument `admin`."),
        ] {
            let r = client
                .mcp_call("/api/mcp/auto", "delete_api_users_id", args)
                .await;
            assert_eq!((result(&r)["isError"].clone(), text(&r)), (json!(true), why.to_string()));
        }
        // A path argument stays one segment.
        let r = client
            .mcp_call("/api/mcp/auto", "delete_api_users_id", json!({ "id": "1/../2" }))
            .await;
        assert_eq!(result(&r)["isError"], true);
        assert_eq!(t.count("users").await, 2, "[{}]", t.name);
        t
    })
    .await;
}

async fn require_secret(ctx: Ctx) -> HookResult<Ctx> {
    match ctx.req.bearer_token() {
        Some("secret") => Ok(ctx),
        _ => Err(ApiError::unauthorized("auth.required", "Unauthorized").into()),
    }
}

#[tokio::test]
async fn without_mcp_auth_the_callers_headers_reach_the_route() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            let users = api.resource("users", &crate::common::schema::users::TABLE);
            users.middleware(require_secret);
            users.show().mcp("Shows one user.");
            api.mcp_profiles(mcp::RESTRICTED, []);
        });
        let client = app.test_client();
        let call = |client: kervan::testing::TestClient| async move {
            client
                .mcp_call("/api/mcp/restricted", "get_api_users_id", json!({ "id": 1 }))
                .await
        };
        let r = call(client.clone()).await;
        assert!(text(&r).starts_with("HTTP 401 Unauthorized"), "[{}] {}", t.name, r.text);
        let r = call(client.with_header("authorization", "Bearer secret")).await;
        assert!(text(&r).starts_with("HTTP 404 Not Found"), "[{}] the middleware let it through: {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn all_routes_profiles_respect_no_mcp_and_exclusions() {
    each_backend(ddl, |t| async move {
        const SOME: McpProfile = McpProfile::new("some")
            .methods(&[McpMethod::Get, McpMethod::Delete])
            .all_routes()
            .exclude("/api/users/{id}");
        let app = app(&t, |api| {
            let users = api.resource("users", &crate::common::schema::users::TABLE);
            users
                .paginate(PerPage { default: 10, min: 1, max: 10 })
                .mcp("Lists users.");
            users
                .show()
                .mcp(McpTool::new("Shows a user.").profile(mcp::RESTRICTED));
            users.delete().no_mcp();
            api.route(route::get("/health"))
                .handler(|_ctx: Ctx| async { Ok(Response::text(StatusCode::OK, "ok")) })
                .mcp(McpTool::new("Says whether the API is up.").name("health"));
            api.mcp_profiles(SOME, [mcp::RESTRICTED]);
            api.openapi("/openapi.json");
        });
        let client = app.test_client();
        let list = client
            .mcp_request("/api/mcp/some", "tools/list", json!({}))
            .await;
        assert_eq!(names(&list), ["get_api_users", "health"], "[{}]", t.name);
        let list = client
            .mcp_request("/api/mcp/restricted", "tools/list", json!({}))
            .await;
        assert_eq!(names(&list), ["get_api_users", "get_api_users_id", "health"]);
        let r = client.mcp_call("/api/mcp/some", "health", json!({})).await;
        assert_eq!(text(&r), "ok");
        assert!(app.mcp_tools().contains("health  →  GET /api/health"), "{}", app.mcp_tools());
        t
    })
    .await;
}

#[tokio::test]
async fn bulk_endpoints_are_tools_with_their_body() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            let users = api.resource("users", &crate::common::schema::users::TABLE);
            users
                .bulk_insert()
                .max_items(10)
                .fillable([crate::common::schema::users::EMAIL, crate::common::schema::users::NAME])
                .mcp("Adds up to 10 users at once; all or none.");
            users
                .bulk_delete()
                .max_items(10)
                .mcp("Deletes up to 10 users by id; all or none.");
            let notes = api.resource("notes", &crate::common::schema::notes::TABLE);
            notes.soft_delete(crate::common::schema::notes::DELETED_AT);
            notes
                .bulk_force_delete()
                .max_items(10)
                .mcp("Deletes up to 10 notes for real, trashed or not; all or none.");
            api.mcp_profiles(mcp::AUTO, []);
        });
        let client = app.test_client();
        let listed = names(&client.mcp_request("/api/mcp/auto", "tools/list", json!({})).await);
        assert!(listed.contains(&"post_api_users_bulk".to_string()), "{listed:?}");
        assert!(listed.contains(&"delete_api_notes_bulk_force".to_string()), "{listed:?}");

        let body = json!({ "items": [{ "email": "a@example.com", "name": "Ada" }, { "email": "b@example.com", "name": "Bo" }] });
        let tool = client
            .mcp_call("/api/mcp/auto", "post_api_users_bulk", json!({ "body": body }))
            .await;
        assert_eq!(result(&tool)["isError"], false, "[{}] {}", t.name, tool.text);
        assert_eq!(result(&tool)["structuredContent"]["data"][1]["name"], "Bo");

        let tool = client
            .mcp_call("/api/mcp/auto", "delete_api_users_bulk", json!({ "body": { "ids": [1, 2] } }))
            .await;
        assert_eq!(result(&tool)["structuredContent"], json!({ "deleted": 2 }), "[{}] {}", t.name, tool.text);
        assert_eq!(t.count("users").await, 0);
        t
    })
    .await;
}
