//! `/api/posts` and `/api/users/{user_id}/posts` (`src/tables/posts/`).

use crate::common::each_backend;
use kervan::serde_json::json;

async fn author(env: &crate::common::Env) -> i64 {
    env.client
        .post("/api/users", json!({ "email": "author@x.io", "name": "Author" }))
        .await
        .body["id"]
        .as_i64()
        .unwrap_or_default()
}

#[tokio::test]
async fn drafts_are_hidden_from_readers() {
    each_backend(|env| async move {
        let user = author(&env).await;
        let draft = env
            .client
            .post("/api/posts", json!({ "user_id": user, "title": "Draft", "body": "..." }))
            .await;
        assert_eq!(draft.status, 201, "{}", draft.text);
        assert_eq!(draft.body["published"], false, "database default");
        let live = env
            .admin
            .post("/api/posts", json!({ "user_id": user, "title": "Live", "body": "...", "published": true }))
            .await;

        let list = env.client.get("/api/posts").await;
        assert_eq!(list.body["pagination"]["total"], 1, "[{}]", env.backend);
        assert_eq!(list.body["data"][0]["title"], "Live");
        assert_eq!(list.body["pagination"]["perPage"], 20, "the resource overrides the preset");

        let draft_id = draft.body["id"].as_i64().unwrap_or_default();
        assert_eq!(
            env.client
                .get(&format!("/api/posts/{draft_id}"))
                .await
                .status,
            404
        );
        let live_id = live.body["id"].as_i64().unwrap_or_default();
        assert_eq!(
            env.client
                .get(&format!("/api/posts/{live_id}"))
                .await
                .status,
            200
        );

        // The posts scope: a visitor cannot reach a draft, an admin can.
        let body = json!({ "title": "Draft", "body": "Done", "published": true });
        let path = format!("/api/posts/{draft_id}");
        assert_eq!(env.client.put(&path, body.clone()).await.status, 404, "[{}]", env.backend);
        assert_eq!(env.admin.get(&path).await.status, 200, "[{}] admins see drafts", env.backend);
        assert_eq!(env.admin.get("/api/posts").await.body["pagination"]["total"], 2, "[{}]", env.backend);
        let published = env.admin.put(&path, body).await;
        assert_eq!(published.status, 200, "{}", published.text);
        assert_eq!(env.client.get("/api/posts").await.body["pagination"]["total"], 2);
    })
    .await;
}

#[tokio::test]
async fn the_author_must_exist() {
    each_backend(|env| async move {
        let r = env
            .client
            .post("/api/posts", json!({ "user_id": 404, "title": "Hello", "body": "x" }))
            .await;
        assert_eq!(r.status, 400, "[{}]", env.backend);
        assert_eq!(r.body["errors"]["user_id"][0]["code"], "reference", "[{}]", env.backend);
        let r = env
            .client
            .post("/api/posts", json!({ "user_id": "one", "title": "Hello", "body": "x" }))
            .await;
        assert_eq!(r.body["errors"]["user_id"][0]["code"], "integer", "a rule, before the type check");
        let r = env
            .admin
            .post("/api/posts", json!({ "user_id": 1, "title": "Hi", "body": "x", "published": "yes" }))
            .await;
        assert_eq!(r.body["errors"]["published"][0]["message"], "The published must be true or false.");
        assert_eq!(r.body["errors"]["title"][0]["params"], json!({ "field": "title", "n": 3 }));
    })
    .await;
}

// docs:start test_soft_delete
#[tokio::test]
async fn deleted_posts_disappear_until_forced_out() {
    each_backend(|env| async move {
        let user = author(&env).await;
        let post = env
            .admin
            .post("/api/posts", json!({ "user_id": user, "title": "Old", "body": "...", "published": true }))
            .await;
        let path = format!("/api/posts/{}", post.body["id"].as_i64().unwrap_or_default());

        assert_eq!(env.admin.delete(&path).await.status, 204, "[{}]", env.backend);
        assert_eq!(env.client.get(&path).await.status, 404);
        assert_eq!(env.client.get("/api/posts").await.body["pagination"]["total"], 0);

        assert_eq!(env.client.delete(&format!("{path}/force")).await.status, 401, "force needs the admin token");
        assert_eq!(env.admin.delete(&format!("{path}/force")).await.status, 204, "[{}]", env.backend);
        assert_eq!(env.admin.delete(&format!("{path}/force")).await.status, 404, "[{}] gone for real", env.backend);
    })
    .await;
}
// docs:end test_soft_delete

#[tokio::test]
async fn a_users_posts_live_under_the_user() {
    each_backend(|env| async move {
        let ada = author(&env).await;
        let path = format!("/api/users/{ada}/posts");
        let r = env
            .admin
            .post(&path, json!({ "title": "Mine", "body": "...", "published": true, "user_id": 999 }))
            .await;
        assert_eq!((r.status, &r.body["user_id"]), (201, &json!(ada)), "[{}] {}", env.backend, r.text);

        let list = env.client.get(&path).await;
        assert_eq!(list.body["pagination"]["total"], 1, "[{}]", env.backend);
        assert_eq!(env.client.get("/api/users/999/posts").await.status, 404, "[{}]", env.backend);
    })
    .await;
}

#[tokio::test]
async fn readers_can_sort_filter_and_pick_fields() {
    each_backend(|env| async move {
        let ada = author(&env).await;
        for title in ["First", "Second"] {
            let body = json!({ "user_id": ada, "title": title, "body": "...", "published": true });
            assert_eq!(env.admin.post("/api/posts", body).await.status, 201);
        }
        let list = env.client.get("/api/posts?fields=title").await;
        assert_eq!(
            list.body["data"],
            json!([{ "title": "Second" }, { "title": "First" }]),
            "[{}] newest first",
            env.backend
        );

        let by_title = env.client.get("/api/posts?sort=title&fields=title").await;
        assert_eq!(by_title.body["data"][0]["title"], "First");

        let q = "%7B%22author.name%22%3A%22Author%22%2C%22title.%24like%22%3A%22F*%22%7D"; // {"author.name":"Author","title.$like":"F*"}
        let filtered = env.client.get(&format!("/api/posts?q={q}")).await;
        assert_eq!(filtered.body["pagination"]["total"], 1, "[{}] {}", env.backend, filtered.text);
    })
    .await;
}

#[tokio::test]
async fn a_post_can_bring_its_author() {
    each_backend(|env| async move {
        let ada = author(&env).await;
        let body = json!({ "user_id": ada, "title": "Hello", "body": "...", "published": true });
        let post = env.admin.post("/api/posts", body).await.body["id"].clone();

        let r = env
            .client
            .get(&format!("/api/posts/{post}?with=author"))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["author"]["display_name"], "Author", "the include uses the author's view");
        assert_eq!(r.body["author"].get("email"), None, "[{}] the view hides the email", env.backend);
    })
    .await;
}

#[tokio::test]
async fn post_writes_refuse_unknown_keys() {
    each_backend(|env| async move {
        let ada = author(&env).await;
        let r = env
            .client
            .post("/api/posts", json!({ "user_id": ada, "title": "Hello", "body": "x", "views": 9 }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["errors"]["views"][0]["code"], "not_allowed");

        let post = env
            .admin
            .post("/api/posts", json!({ "user_id": ada, "title": "Hello", "body": "x", "published": true }))
            .await;
        let path = format!("/api/posts/{}", post.body["id"]);
        let r = env.client.patch(&path, json!({ "user_id": 7 })).await;
        assert_eq!(r.status, 400, "[{}] PATCH cannot move a post to another author: {}", env.backend, r.text);

        let r = env
            .client
            .patch(&path, json!({ "title": "Hello again" }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(
            (&r.body["title"], &r.body["body"]),
            (&json!("Hello again"), &json!("x")),
            "only the sent field changes"
        );
    })
    .await;
}

#[tokio::test]
async fn the_list_can_bring_authors() {
    each_backend(|env| async move {
        let ada = author(&env).await;
        let body = json!({ "user_id": ada, "title": "Hello", "body": "...", "published": true });
        assert_eq!(env.admin.post("/api/posts", body).await.status, 201);

        let r = env.client.get("/api/posts?with=author").await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["data"][0]["author"]["display_name"], "Author", "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["data"][0]["author"].get("email"), None, "the include uses the public view");
    })
    .await;
}

#[tokio::test]
async fn published_posts_can_be_searched() {
    each_backend(|env| async move {
        let user = author(&env).await;
        for (title, body, published) in [
            ("Async Rust", "Tasks, futures and executors.", true),
            ("Rust macros", "Declarative and procedural.", true),
            ("Rust draft", "Not ready.", false),
        ] {
            let r = env
                .admin
                .post("/api/posts", json!({ "user_id": user, "title": title, "body": body, "published": published }))
                .await;
            assert_eq!(r.status, 201, "{}", r.text);
        }
        // The index is updated after each commit, in the background.
        env.app.search_settled().await;

        let found = env
            .client
            .get("/api/posts/search?text=rust&with=author")
            .await;
        assert_eq!(found.status, 200, "[{}] {}", env.backend, found.text);
        assert_eq!(found.body["pagination"]["total"], 2, "[{}] the draft is filtered out", env.backend);
        assert_eq!(found.body["data"][0]["author"]["name"], "Author");
        assert_eq!(
            found.body["data"][0]["_highlight"]["title"][0][1],
            json!({ "text": "Rust", "match": true }),
            "[{}] {}",
            env.backend,
            found.text
        );
        let both = env
            .client
            .get("/api/posts/search?text=async%20executors")
            .await;
        assert_eq!(both.body["pagination"]["total"], 1, "[{}] one word in the title, one in the body", env.backend);
        let typo = env.client.get("/api/posts/search?text=executers").await;
        assert_eq!(typo.body["data"][0]["title"], "Async Rust", "[{}] a typo still matches the body", env.backend);
        assert_eq!(env.client.get("/api/posts/search").await.status, 400, "text is required");
        let mine = env
            .client
            .get(&format!("/api/posts/search?text=rust&q=%7B%22user_id%22%3A{user}%7D"))
            .await;
        assert_eq!(mine.body["pagination"]["total"], 2, "[{}] {}", env.backend, mine.text);
        let other = env
            .client
            .get("/api/posts/search?text=rust&q=%7B%22user_id%22%3A999999%7D")
            .await;
        assert_eq!(other.body["pagination"]["total"], 0, "[{}] {}", env.backend, other.text);

        let newest = env
            .client
            .get("/api/posts/search?text=rust&sort=-created_at")
            .await;
        let titles: Vec<&str> = newest.body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["title"].as_str())
            .collect();
        assert_eq!(titles, ["Rust macros", "Async Rust"], "[{}] newest first: {}", env.backend, newest.text);

        let id = found.body["data"][0]["id"].as_i64().unwrap_or_default();
        assert_eq!(env.admin.delete(&format!("/api/posts/{id}")).await.status, 204);
        env.app.search_settled().await;
        let after = env.client.get("/api/posts/search?text=rust").await;
        assert_eq!(after.body["pagination"]["total"], 1, "[{}] a deleted post leaves the index", env.backend);
        assert_eq!(
            env.search.ids(&golden::search::POSTS_INDEX).len(),
            2,
            "the draft stays indexed, filtered by `published`"
        );
    })
    .await;
}

#[tokio::test]
async fn admins_publish_and_delete_selected_posts_all_or_none() {
    each_backend(|env| async move {
        let user = author(&env).await;
        let mut ids = Vec::new();
        for title in ["One", "Two", "Three"] {
            let r = env
                .client
                .post("/api/posts", json!({ "user_id": user, "title": title, "body": "..." }))
                .await;
            ids.push(r.body["id"].clone());
        }
        let publish = json!({ "ids": [ids[0], ids[1]], "set": { "published": true } });
        assert_eq!(
            env.client
                .patch("/api/posts/bulk", publish.clone())
                .await
                .status,
            401,
            "admins only"
        );

        // One id that does not exist: nothing is published.
        let r = env
            .admin
            .patch("/api/posts/bulk", json!({ "ids": [ids[0], 999], "set": { "published": true } }))
            .await;
        assert_eq!(r.status, 404, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["params"]["missing"], json!([999]));
        assert_eq!(env.client.get("/api/posts").await.body["pagination"]["total"], 0, "[{}]", env.backend);

        let r = env.admin.patch("/api/posts/bulk", publish).await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["data"][1]["published"], true);
        assert_eq!(env.client.get("/api/posts").await.body["pagination"]["total"], 2, "[{}]", env.backend);

        let r = env
            .admin
            .delete_json("/api/posts/bulk", json!({ "ids": [ids[0], ids[2]] }))
            .await;
        assert_eq!(r.body, json!({ "deleted": 2 }), "[{}] {}", env.backend, r.text);
        assert_eq!(env.admin.get("/api/posts").await.body["pagination"]["total"], 1, "soft-deleted");

        // Force: the soft-deleted ids[0] and the live ids[1] go for real.
        let force = json!({ "ids": [ids[0], ids[1]] });
        assert_eq!(
            env.client
                .delete_json("/api/posts/bulk/force", force.clone())
                .await
                .status,
            401,
            "admins only"
        );
        let r = env
            .admin
            .delete_json("/api/posts/bulk/force", force.clone())
            .await;
        assert_eq!(r.body, json!({ "deleted": 2 }), "[{}] {}", env.backend, r.text);
        let r = env.admin.delete_json("/api/posts/bulk/force", force).await;
        assert_eq!(r.status, 404, "gone for real: {}", r.text);
        assert_eq!(r.body["params"]["missing"], json!([ids[0], ids[1]]));
    })
    .await;
}

/// `visible_posts`: published posts OR, for a signed-in user, their own drafts. Another
/// author's draft stays a 404; the search engine gets the same OR.
#[tokio::test]
async fn a_signed_in_author_also_sees_their_own_drafts() {
    each_backend(|env| async move {
        let web = env.client.with_header("origin", "http://localhost:5173");
        let account = json!({ "email": "ada@example.com", "name": "Ada", "password": "correct horse battery" });
        let registered = web.post("/api/auth/register", account).await;
        assert_eq!(registered.status, 201, "[{}] {}", env.backend, registered.text);
        let login = web
            .post("/api/auth/login", json!({ "email": "ada@example.com", "password": "correct horse battery" }))
            .await;
        let cookie = login
            .headers
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("session="))
            .and_then(|v| v.split(';').next())
            .unwrap_or_default()
            .to_string();
        let ada = web.with_header("cookie", &cookie);
        let ada_id = ada.get("/api/auth/me").await.body["id"]
            .as_i64()
            .unwrap_or_default();
        let other = author(&env).await;
        let mut ids = Vec::new();
        for (user, title, published) in
            [(ada_id, "Ada draft", false), (other, "Other draft", false), (other, "Live", true)]
        {
            let r = env
                .admin
                .post("/api/posts", json!({ "user_id": user, "title": title, "body": "...", "published": published }))
                .await;
            assert_eq!(r.status, 201, "{}", r.text);
            ids.push(r.body["id"].as_i64().unwrap_or_default());
        }
        env.app.search_settled().await;

        let titles = |body: &kervan::serde_json::Value| {
            let mut t: Vec<String> = body["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["title"].as_str().map(String::from))
                .collect();
            t.sort();
            t
        };
        let list = ada.get("/api/posts").await;
        assert_eq!(titles(&list.body), ["Ada draft", "Live"], "[{}] {}", env.backend, list.text);
        assert_eq!(ada.get(&format!("/api/posts/{}", ids[0])).await.status, 200, "[{}]", env.backend);
        assert_eq!(ada.get(&format!("/api/posts/{}", ids[1])).await.status, 404, "[{}]", env.backend);
        assert_eq!(titles(&env.client.get("/api/posts").await.body), ["Live"], "[{}] a visitor", env.backend);
        let found = ada.get("/api/posts/search?text=draft").await;
        assert_eq!(titles(&found.body), ["Ada draft"], "[{}] {}", env.backend, found.text);
    })
    .await;
}

/// `posts::policy`: `published` is written by admins only, on every endpoint. A visitor may
/// still submit a draft, and edit the title of a post they can see.
#[tokio::test]
async fn only_admins_publish() {
    each_backend(|env| async move {
        let ada = author(&env).await;
        let r = env
            .client
            .post("/api/posts", json!({ "user_id": ada, "title": "Draft", "body": "..." }))
            .await;
        assert_eq!(r.status, 201, "[{}] a draft: {}", env.backend, r.text);
        let r = env
            .client
            .post("/api/posts", json!({ "user_id": ada, "title": "Live", "body": "...", "published": true }))
            .await;
        assert_eq!(r.status, 403, "[{}] {}", env.backend, r.text);
        assert_eq!(
            r.body["params"],
            json!({ "reason": "post.publish_admins_only", "action": "create", "column": "published" })
        );

        let live = env
            .admin
            .post("/api/posts", json!({ "user_id": ada, "title": "Live", "body": "...", "published": true }))
            .await;
        let path = format!("/api/posts/{}", live.body["id"]);
        let r = env.client.patch(&path, json!({ "published": false })).await;
        assert_eq!((r.status, r.body["params"]["column"].clone()), (403, json!("published")), "[{}]", env.backend);
        let r = env
            .client
            .patch(&path, json!({ "title": "Live again" }))
            .await;
        assert_eq!(r.status, 200, "[{}] the column rule runs only for `published`: {}", env.backend, r.text);
    })
    .await;
}
