//! The JSON-RPC side: both protocol eras, the headers, the transport rules.

use axum::http::Method;
use kervan::prelude::*;
use serde_json::json;

use super::{app, names, users};
use crate::common::each_backend;
use crate::common::schema::ddl;

const PATH: &str = "/api/mcp/restricted";

fn rpc(id: Option<i64>, method: &str, params: serde_json::Value) -> serde_json::Value {
    let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
    if let Some(id) = id {
        message["id"] = json!(id);
    }
    message
}

#[tokio::test]
async fn the_earlier_revisions_start_with_initialize() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            users(api);
            api.mcp_profiles(mcp::RESTRICTED, []);
            api.openapi_base(json!({ "info": { "title": "Shop", "version": "2.1.0" } }));
        });
        let client = app.test_client();
        let r = client
            .post(PATH, rpc(Some(1), "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "c", "version": "1" } })))
            .await;
        assert_eq!(r.body["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r.body["result"]["serverInfo"], json!({ "name": "Shop", "version": "2.1.0" }));
        assert_eq!(r.body["result"]["capabilities"], json!({ "tools": { "listChanged": false } }));

        // An unknown version gets the newest one this server speaks.
        let r = client
            .post(PATH, rpc(Some(2), "initialize", json!({ "protocolVersion": "2024-01-01" })))
            .await;
        assert_eq!(r.body["result"]["protocolVersion"], "2025-11-25");

        let r = client
            .post(PATH, rpc(None, "notifications/initialized", json!({})))
            .await;
        assert_eq!((r.status, r.text.as_str()), (202, ""));

        let legacy = client.with_header("mcp-protocol-version", "2025-06-18");
        let r = legacy.post(PATH, rpc(Some(3), "tools/list", json!({}))).await;
        assert_eq!(names(&r), ["get_api_users", "get_api_users_id"], "[{}]", t.name);
        assert!(r.body["result"].get("resultType").is_none());
        let r = legacy
            .post(PATH, rpc(Some(4), "tools/call", json!({ "name": "get_api_users", "arguments": {} })))
            .await;
        assert_eq!(r.body["result"]["structuredContent"]["data"], json!([]));
        assert_eq!(legacy.post(PATH, rpc(Some(5), "ping", json!({}))).await.body["result"], json!({}));

        let r = client
            .with_header("mcp-protocol-version", "1999-01-01")
            .post(PATH, rpc(Some(6), "tools/list", json!({})))
            .await;
        assert_eq!(r.status, 400);
        t
    })
    .await;
}

#[tokio::test]
async fn the_2026_revision_checks_its_headers_and_version() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            users(api);
            api.mcp_profiles(mcp::RESTRICTED, []);
        });
        let client = app.test_client();
        let r = client.mcp_request(PATH, "server/discover", json!({})).await;
        assert_eq!(r.body["result"]["supportedVersions"][0], "2026-07-28");
        assert_eq!(r.body["result"]["capabilities"], json!({ "tools": {} }));
        assert!(r.body["result"]["_meta"]["io.modelcontextprotocol/serverInfo"].is_object());

        let meta = |version: &str| {
            json!({ "_meta": {
                "io.modelcontextprotocol/protocolVersion": version,
                "io.modelcontextprotocol/clientCapabilities": {},
            } })
        };
        let headers = client
            .with_header("mcp-protocol-version", "2026-07-28")
            .with_header("mcp-method", "tools/list");
        let r = headers
            .post(PATH, rpc(Some(1), "tools/list", meta("2026-07-28")))
            .await;
        assert_eq!(names(&r), ["get_api_users", "get_api_users_id"], "[{}] {}", t.name, r.text);

        let r = headers
            .post(PATH, rpc(Some(1), "tools/list", meta("2030-01-01")))
            .await;
        assert_eq!((r.status, r.body["error"]["code"].as_i64()), (400, Some(-32022)));
        assert_eq!(r.body["error"]["data"]["requested"], "2030-01-01");

        // The headers must say what the body says.
        let r = client
            .with_header("mcp-protocol-version", "2026-07-28")
            .with_header("mcp-method", "tools/call")
            .post(PATH, rpc(Some(1), "tools/list", meta("2026-07-28")))
            .await;
        assert_eq!((r.status, r.body["error"]["code"].as_i64()), (400, Some(-32020)));
        let r = client
            .with_header("mcp-protocol-version", "2026-07-28")
            .with_header("mcp-method", "tools/call")
            .with_header("mcp-name", "get_api_users_id")
            .post(
                PATH,
                rpc(Some(1), "tools/call", {
                    let mut p = meta("2026-07-28");
                    p["name"] = json!("get_api_users");
                    p
                }),
            )
            .await;
        assert_eq!(r.body["error"]["code"], -32020);

        let r = headers
            .post(
                PATH,
                rpc(
                    Some(1),
                    "tools/list",
                    json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }),
                ),
            )
            .await;
        assert_eq!((r.status, r.body["error"]["code"].as_i64()), (400, Some(-32602)));

        let r = client.mcp_request(PATH, "resources/list", json!({})).await;
        assert_eq!((r.status, r.body["error"]["code"].as_i64()), (404, Some(-32601)));
        t
    })
    .await;
}

#[tokio::test]
async fn the_transport_rules() {
    each_backend(ddl, |t| async move {
        let app = app(&t, |api| {
            users(api);
            api.mcp_profiles(mcp::RESTRICTED, []);
            api.mcp_origins(["https://app.example.com"]);
        });
        let client = app.test_client();
        for method in [Method::GET, Method::DELETE] {
            let r = client.send_raw(method, PATH, "").await;
            assert_eq!((r.status, r.header("allow")), (405, Some("POST".to_string())));
        }
        let r = client
            .with_header("origin", "https://evil.example.com")
            .mcp_request(PATH, "tools/list", json!({}))
            .await;
        assert_eq!(r.status, 403, "[{}]", t.name);
        let r = client
            .with_header("origin", "https://app.example.com")
            .mcp_request(PATH, "tools/list", json!({}))
            .await;
        assert_eq!(r.status, 200);

        let r = client
            .post(PATH, json!([rpc(Some(1), "tools/list", json!({}))]))
            .await;
        assert_eq!((r.status, r.body["error"]["code"].as_i64()), (400, Some(-32600)));
        let r = client.send_raw(Method::POST, PATH, "{not json").await;
        assert_eq!(r.body["error"]["code"], -32700);
        t
    })
    .await;
}
