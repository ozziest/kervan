//! `/api/posts/{post_id}/notes` (`src/tables/notes.rs`): a shared table, read and written
//! through a relation with `.where_eq(notes::TARGET_TYPE, "posts")`.

use crate::common::{Env, each_backend};
use golden::schema::notes;
use kervan::serde_json::{Value, json};

/// A published post, its id.
async fn seed(env: &Env) -> i64 {
    let user = env
        .client
        .post("/api/users", json!({ "email": "a@x.io", "name": "Author" }))
        .await
        .body["id"]
        .as_i64()
        .unwrap_or_default();
    env.admin
        .post("/api/posts", json!({ "user_id": user, "title": "Live", "body": "...", "published": true }))
        .await
        .body["id"]
        .as_i64()
        .unwrap_or_default()
}

fn bodies(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n["body"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn a_post_reads_and_writes_only_its_own_notes() {
    each_backend(|env| async move {
        let post = seed(&env).await;
        // A note of another table with the same target_id: never a note of this post.
        let mut other = kervan::Record::new();
        other.set(notes::TARGET_TYPE, json!("tags"));
        other.set(notes::TARGET_ID, json!(post));
        other.set(notes::BODY, json!("a tag's note"));
        kervan::Db::new(env.db.clone())
            .insert(&notes::TABLE, &other)
            .await
            .expect("insert");

        let path = format!("/api/posts/{post}/notes");
        let r = env.client.post(&path, json!({ "body": "hi" })).await;
        assert_eq!(r.status, 401, "[{}] admins only", env.backend);
        let r = env
            .admin
            .post(&path, json!({ "body": "Check the dates." }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["target_type"], "posts", "[{}] Kervan set it", env.backend);
        assert_eq!(r.body["target_id"], post, "[{}] from the URL", env.backend);

        let r = env.client.get(&path).await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(bodies(&r.body["data"]), ["Check the dates."], "[{}] not the tag's note", env.backend);
        assert_eq!(env.client.get("/api/posts/999999/notes").await.status, 404, "[{}]", env.backend);
    })
    .await;
}

/// `"notes": [".."]` on `POST /posts` and `PATCH /posts/{id}` (`notes_nested` in
/// `src/tables/posts.rs`): `.input(..)` turns plain texts into rows, `before_each` tidies them,
/// `.replace()` makes the patch list the post's notes.
#[tokio::test]
async fn a_post_writes_its_notes_in_the_same_request() {
    each_backend(|env| async move {
        let user = env
            .client
            .post("/api/users", json!({ "email": "a@x.io", "name": "Author" }))
            .await
            .body["id"]
            .as_i64()
            .unwrap_or_default();
        let r = env
            .admin
            .post(
                "/api/posts",
                json!({ "user_id": user, "title": "Live", "body": "...", "published": true, "notes": ["  Check the dates ", "Ask Ada"] }),
            )
            .await;
        assert_eq!(r.status, 201, "[{}] {}", env.backend, r.text);
        let post = r.body["id"].as_i64().unwrap_or_default();
        assert_eq!(bodies(&r.body["notes"]), ["Check the dates", "Ask Ada"], "[{}] before_each trimmed", env.backend);
        assert_eq!(r.body["notes"][0]["target_id"], post, "[{}] {}", env.backend, r.text);
        assert!(r.body["notes"][0].get("target_type").is_none(), "[{}] the view hides it", env.backend);

        // Not the shape the input type takes: 400 on `notes`, nothing written.
        let bad = json!({ "user_id": user, "title": "X", "body": "...", "published": true, "notes": [{ "body": "x" }] });
        let r = env.admin.post("/api/posts", bad).await;
        assert_eq!(r.status, 400, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["errors"]["notes"][0]["code"], "input", "[{}] {}", env.backend, r.text);
        // The rules still run on what the hook gave.
        let empty = json!({ "user_id": user, "title": "X", "body": "...", "published": true, "notes": [""] });
        let r = env.admin.post("/api/posts", empty).await;
        assert_eq!(r.body["errors"]["notes.0.body"][0]["code"], "required", "[{}] {}", env.backend, r.text);

        // PATCH: the sent list replaces the notes; not sent, they stay.
        let r = env.admin.patch(&format!("/api/posts/{post}"), json!({ "notes": ["Only this"] })).await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(bodies(&r.body["notes"]), ["Only this"], "[{}]", env.backend);
        let r = env.admin.patch(&format!("/api/posts/{post}"), json!({ "title": "Renamed" })).await;
        assert!(r.body.get("notes").is_none(), "[{}] {}", env.backend, r.text);
        let listed = env.client.get(&format!("/api/posts/{post}/notes")).await;
        assert_eq!(bodies(&listed.body["data"]), ["Only this"], "[{}] {}", env.backend, listed.text);
    })
    .await;
}
