//! `/api/mcp/{reader,editor}` (`src/mcp.rs`, the `.mcp(..)` lines of `src/tables/tags.rs`).

use kervan::serde_json::{Value, json};

use crate::common::each_backend;

fn names(r: &kervan::testing::TestResponse) -> Vec<&str> {
    r.body["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str())
        .collect()
}

#[tokio::test]
async fn each_profile_offers_its_tools() {
    each_backend(|env| async move {
        let reader = env
            .client
            .mcp_request("/api/mcp/reader", "tools/list", json!({}))
            .await;
        assert_eq!(names(&reader), ["get_api_tags", "get_api_tags_id"], "[{}] {}", env.backend, reader.text);
        let editor = env
            .client
            .mcp_request("/api/mcp/editor", "tools/list", json!({}))
            .await;
        assert_eq!(names(&editor), ["get_api_tags", "get_api_tags_id", "post_api_tags", "patch_api_tags_id"]);
    })
    .await;
}

#[tokio::test]
async fn a_tool_call_is_the_http_request() {
    each_backend(|env| async move {
        let call = |path: &'static str, tool: &'static str, args: Value| {
            let client = env.client.clone();
            async move { client.mcp_call(path, tool, args).await }
        };
        let r = call("/api/mcp/editor", "post_api_tags", json!({ "body": { "name": "rust" } })).await;
        let tag = r.body["result"]["structuredContent"].clone();
        assert_eq!(
            (r.body["result"]["isError"].clone(), tag["name"].clone()),
            (json!(false), json!("rust")),
            "[{}] {}",
            env.backend,
            r.text
        );

        let id = tag["id"].clone();
        let http = env.client.get(&format!("/api/tags/{id}")).await;
        let r = call("/api/mcp/reader", "get_api_tags_id", json!({ "id": id })).await;
        assert_eq!(r.body["result"]["structuredContent"], http.body);

        // The rules of the route apply: a one-letter name is the route's own 400.
        let r = call("/api/mcp/editor", "patch_api_tags_id", json!({ "id": id, "body": { "name": "x" } })).await;
        let text = r.body["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(text.starts_with("HTTP 400 Bad Request"), "{text}");

        // The reader cannot add.
        let r = call("/api/mcp/reader", "post_api_tags", json!({ "body": { "name": "go" } })).await;
        assert_eq!(r.body["error"]["code"], -32602);
        assert_eq!(env.client.get("/api/tags").await.body["pagination"]["total"], 1);
    })
    .await;
}
