//! `/api/tags` (`src/tables/tags.rs`).

use kervan::serde_json::json;

use crate::common::each_backend;

#[tokio::test]
async fn tags_are_crud() {
    each_backend(|env| async move {
        let r = env
            .client
            .post("/api/tags", json!({ "name": "rust" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", env.backend, r.text);
        let id = r.body["id"].as_i64().unwrap_or_default();
        let path = format!("/api/tags/{id}");
        assert_eq!(
            env.client
                .patch(&path, json!({ "name": "rustlang" }))
                .await
                .body["name"],
            "rustlang"
        );
        assert_eq!(env.client.get("/api/tags").await.body["pagination"]["total"], 1);
        assert_eq!(
            env.client
                .post("/api/tags", json!({ "name": "x" }))
                .await
                .status,
            400,
            "rules apply"
        );
        assert_eq!(env.client.delete(&path).await.status, 401, "delete is admin-only");
        assert_eq!(env.admin.delete(&path).await.status, 204);
    })
    .await;
}

#[tokio::test]
async fn put_finds_a_tag_by_name_or_creates_it() {
    each_backend(|env| async move {
        let first = env.client.put("/api/tags", json!({ "name": "rust" })).await;
        assert_eq!(first.status, 201, "[{}] {}", env.backend, first.text);
        let again = env.client.put("/api/tags", json!({ "name": "rust" })).await;
        assert_eq!(again.status, 200, "[{}] {}", env.backend, again.text);
        assert_eq!(again.body["id"], first.body["id"], "the same tag");
        assert_eq!(env.client.get("/api/tags").await.body["pagination"]["total"], 1);
    })
    .await;
}

#[tokio::test]
async fn the_tag_list_is_cached_until_a_write() {
    each_backend(|env| async move {
        env.client
            .post("/api/tags", json!({ "name": "rust" }))
            .await;
        let cache = |r: &kervan::testing::TestResponse| r.header("x-kervan-cache");
        assert_eq!(cache(&env.client.get("/api/tags").await).as_deref(), Some("Missed"));
        assert_eq!(cache(&env.client.get("/api/tags").await).as_deref(), Some("Hit"));
        env.client
            .put("/api/tags", json!({ "name": "sqlite" }))
            .await;
        let fresh = env.client.get("/api/tags").await;
        assert_eq!(cache(&fresh).as_deref(), Some("Missed"), "[{}] the upsert cleared it", env.backend);
        assert_eq!(fresh.body["pagination"]["total"], 2);
    })
    .await;
}
