//! `/api/posts/{post_id}/tags`, `?with=tags` and `?q={"tags.name":..}` (`src/tables/post_tags.rs`).

use crate::common::{Env, each_backend};
use kervan::serde_json::{Value, json};

/// A published post and a draft by one author, and the tags rust, sql and web.
async fn seed(env: &Env) -> (i64, i64, Vec<i64>) {
    let user = env
        .client
        .post("/api/users", json!({ "email": "a@x.io", "name": "Author" }))
        .await
        .body["id"]
        .as_i64()
        .unwrap_or_default();
    let post = |title: &str, published: bool| json!({ "user_id": user, "title": title, "body": "...", "published": published });
    let live = env.client.post("/api/posts", post("Live", true)).await.body["id"]
        .as_i64()
        .unwrap_or_default();
    let draft = env
        .client
        .post("/api/posts", post("Draft", false))
        .await
        .body["id"]
        .as_i64()
        .unwrap_or_default();
    let mut tags = Vec::new();
    for name in ["rust", "sql", "web"] {
        tags.push(
            env.client
                .post("/api/tags", json!({ "name": name }))
                .await
                .body["id"]
                .as_i64()
                .unwrap_or_default(),
        );
    }
    (live, draft, tags)
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn admins_link_tags_and_everyone_reads_them() {
    each_backend(|env| async move {
        let (live, _, tags) = seed(&env).await;
        let path = format!("/api/posts/{live}/tags");

        let r = env.client.post(&path, json!({ "ids": [tags[0]] })).await;
        assert_eq!(r.status, 401, "[{}] admins only", env.backend);
        let r = env
            .admin
            .post(&path, json!({ "ids": [tags[1], tags[0]] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body, json!({ "attached": [tags[1], tags[0]] }), "[{}]", env.backend);

        assert_eq!(names(&env.client.get(&path).await.body["data"]), ["rust", "sql"], "[{}]", env.backend);
        let post = env
            .client
            .get(&format!("/api/posts/{live}?with=tags"))
            .await;
        assert_eq!(names(&post.body["tags"]), ["rust", "sql"], "[{}] {}", env.backend, post.text);
        assert!(post.body["tags"][0]["pivot"]["created_at"].is_string(), "[{}] the hook stamped it", env.backend);

        let r = env
            .admin
            .put(&path, json!({ "ids": [tags[2], tags[0]] }))
            .await;
        assert_eq!(r.body, json!({ "attached": [tags[2]], "detached": [tags[1]] }), "[{}]", env.backend);
        let r = env.admin.delete(&format!("{path}/{}", tags[0])).await;
        assert_eq!(r.status, 204, "[{}] {}", env.backend, r.text);
        assert_eq!(names(&env.client.get(&path).await.body["data"]), ["web"], "[{}]", env.backend);
        assert_eq!(env.client.get("/api/tags").await.body["pagination"]["total"], 3, "[{}] tags stay", env.backend);
    })
    .await;
}

#[tokio::test]
async fn posts_are_found_by_tag_once() {
    each_backend(|env| async move {
        let (live, draft, tags) = seed(&env).await;
        for post in [live, draft] {
            let r = env
                .admin
                .post(&format!("/api/posts/{post}/tags"), json!({ "ids": tags }))
                .await;
            assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        }
        let q = |raw: &str| format!("/api/posts?q={}", urlencode(raw));
        let r = env
            .client
            .get(&q(r#"{"tags.name.$in":["rust","sql"]}"#))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["pagination"]["total"], 1, "[{}] the live post once; the draft is hidden", env.backend);
        assert_eq!(env.admin.get(&q(r#"{"tags.name":"web"}"#)).await.body["pagination"]["total"], 2);
        assert_eq!(env.client.get(&q(r#"{"tags.name":"go"}"#)).await.body["pagination"]["total"], 0);
    })
    .await;
}

#[tokio::test]
async fn a_post_has_at_most_five_tags_and_drafts_stay_hidden() {
    each_backend(|env| async move {
        let (live, draft, mut tags) = seed(&env).await;
        for name in ["go", "css", "ops"] {
            tags.push(
                env.client
                    .post("/api/tags", json!({ "name": name }))
                    .await
                    .body["id"]
                    .as_i64()
                    .unwrap_or_default(),
            );
        }
        let r = env
            .admin
            .put(&format!("/api/posts/{live}/tags"), json!({ "ids": tags }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["code"], "post_tags.too_many", "[{}]", env.backend);
        let r = env
            .admin
            .post(&format!("/api/posts/{live}/tags"), json!({ "ids": [999] }))
            .await;
        assert_eq!(r.body["errors"]["ids"][0]["code"], "reference", "[{}] {}", env.backend, r.text);
        assert_eq!(
            env.client
                .get(&format!("/api/posts/{draft}/tags"))
                .await
                .status,
            404,
            "[{}]",
            env.backend
        );
    })
    .await;
}

fn urlencode(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
