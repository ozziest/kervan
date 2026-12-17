//! `/api/users` (`src/tables/users/`).

use crate::common::{each_backend, eventually, signed_in};
use kervan::serde_json::json;

#[tokio::test]
async fn sign_up_normalizes_and_sends_welcome_mail() {
    each_backend(|env| async move {
        let r = env
            .client
            .post("/api/users", json!({ "email": "Ada@Example.COM", "name": "Ada", "age": 36 }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["email"], "ada@example.com");
        eventually("welcome mail", || env.mailer.sent() == ["ada@example.com"]).await;

        let again = env
            .client
            .post("/api/users", json!({ "email": "ada@EXAMPLE.com", "name": "Ada 2" }))
            .await;
        assert_eq!((again.status, again.body["code"].as_str()), (400, Some("user.email_taken")));
        assert_eq!(env.mailer.sent().len(), 1, "a failed sign-up sends no mail");
    })
    .await;
}

#[tokio::test]
async fn validation() {
    each_backend(|env| async move {
        let r = env
            .client
            .post("/api/users", json!({ "email": "not-an-email", "name": "A", "age": 7 }))
            .await;
        assert_eq!(r.status, 400);
        assert_eq!(
            r.body,
            json!({
                "code": "validation",
                "message": "The request has invalid fields.",
                "params": {},
                "errors": {
                    "name": [{ "code": "min.chars", "params": { "field": "name", "n": 2 }, "message": "The name must be at least 2 characters." }],
                    "age": [{ "code": "between", "params": { "field": "age", "low": 13, "high": 130 }, "message": "The age field must be between 13 and 130." }],
                    "email": [{ "code": "email", "params": { "field": "email" }, "message": "The email format is invalid." }],
                },
            }),
            "[{}]",
            env.backend
        );
    })
    .await;
}

#[tokio::test]
async fn update_cannot_change_email_and_touches_updated_at() {
    each_backend(|env| async move {
        let created = env
            .client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await;
        let id = created.body["id"].as_i64().unwrap_or_default();
        let r = env
            .admin
            .put(&format!("/api/users/{id}"), json!({ "name": "Ada L.", "email": "x@y.zz" }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!((r.body["name"].as_str(), r.body["email"].as_str()), (Some("Ada L."), Some("a@b.co")));
        assert!(r.body["updated_at"].as_str() >= created.body["updated_at"].as_str());
    })
    .await;
}

#[tokio::test]
async fn a_user_with_posts_cannot_be_deleted() {
    each_backend(|env| async move {
        let user = env
            .client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await
            .body["id"]
            .as_i64()
            .unwrap_or_default();
        let post = env
            .admin
            .post("/api/posts", json!({ "user_id": user, "title": "Hello", "body": "First" }))
            .await;
        assert_eq!(post.status, 201, "{}", post.text);

        let r = env.admin.delete(&format!("/api/users/{user}")).await;
        assert_eq!(
            (r.status, &r.body["code"], &r.body["params"]),
            (409, &json!("user.has_posts"), &json!({ "posts": 1 })),
            "[{}]",
            env.backend
        );

        // A soft-deleted post still references the user, so it still blocks the delete.
        let post_id = post.body["id"].as_i64().unwrap_or_default();
        assert_eq!(
            env.admin
                .delete(&format!("/api/posts/{post_id}"))
                .await
                .status,
            204
        );
        assert_eq!(env.admin.delete(&format!("/api/users/{user}")).await.status, 409, "[{}]", env.backend);

        assert_eq!(
            env.admin
                .delete(&format!("/api/posts/{post_id}/force"))
                .await
                .status,
            204
        );
        assert_eq!(env.admin.delete(&format!("/api/users/{user}")).await.status, 204);
        assert_eq!(env.client.get(&format!("/api/users/{user}")).await.status, 404);
    })
    .await;
}

#[tokio::test]
async fn deleting_needs_the_admin_token() {
    each_backend(|env| async move {
        let user = env
            .client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await
            .body["id"]
            .as_i64()
            .unwrap_or_default();
        let path = format!("/api/users/{user}");

        let r = env.client.delete(&path).await;
        assert_eq!((r.status, r.body["code"].as_str()), (401, Some("auth.required")), "[{}]", env.backend);
        let wrong = env
            .client
            .with_header("authorization", "Bearer test-admin-tokeX");
        assert_eq!(wrong.delete(&path).await.status, 401, "[{}]", env.backend);
        assert_eq!(env.client.get(&path).await.status, 200, "[{}] still there", env.backend);

        assert_eq!(env.admin.delete(&path).await.status, 204, "[{}]", env.backend);
    })
    .await;
}

#[tokio::test]
async fn patch_changes_only_what_was_sent() {
    each_backend(|env| async move {
        let created = env
            .client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada", "age": 36 }))
            .await;
        let id = created.body["id"].as_i64().unwrap_or_default();

        // `name` is required, but PATCH validates the stored row + the sent fields.
        let r = env
            .admin
            .patch(&format!("/api/users/{id}"), json!({ "age": 37 }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);
        assert_eq!((r.body["name"].as_str(), r.body["age"].as_i64()), (Some("Ada"), Some(37)));

        let r = env
            .admin
            .patch(&format!("/api/users/{id}"), json!({ "age": 7 }))
            .await;
        assert_eq!(r.body["errors"]["age"][0]["code"], "between", "[{}]", env.backend);
    })
    .await;
}

#[tokio::test]
async fn the_user_list_hides_emails() {
    each_backend(|env| async move {
        env.client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada", "age": 36 }))
            .await;
        let list = env.client.get("/api/users").await;
        let first = &list.body["data"][0];
        assert_eq!(first.get("email"), None, "[{}] {}", env.backend, list.text);
        assert_eq!(first["display_name"], "Ada (36)");
    })
    .await;
}

#[tokio::test]
async fn validation_speaks_the_clients_language() {
    each_backend(|env| async move {
        let tr = env
            .client
            .with_header("accept-language", "tr-TR,tr;q=0.9,en;q=0.8");
        let r = tr
            .post("/api/users", json!({ "email": "a@b.co", "name": "A" }))
            .await;
        assert_eq!(
            r.headers
                .get("content-language")
                .and_then(|v| v.to_str().ok()),
            Some("tr")
        );
        assert_eq!(r.body["message"], "İstek geçersiz alanlar içeriyor.", "[{}]", env.backend);
        assert_eq!(
            r.body["errors"]["name"][0],
            json!({ "code": "min.chars", "params": { "field": "name", "n": 2 }, "message": "name en az 2 karakter olmalıdır." }),
            "[{}] the code and params are the same in every language",
            env.backend
        );
    })
    .await;
}

#[tokio::test]
async fn with_posts_gives_the_newest_published_posts_and_drafts_only_to_admins() {
    each_backend(|env| async move {
        let user = env
            .client
            .post("/api/users", json!({ "email": "ada@x.io", "name": "Ada" }))
            .await;
        let id = user.body["id"].as_i64().unwrap_or_default();
        for (title, published) in [("First post", true), ("Draft post", false), ("Third post", true)] {
            let r = env
                .admin
                .post("/api/posts", json!({ "title": title, "body": "text", "published": published, "user_id": id }))
                .await;
            assert_eq!(r.status, 201, "[{}] {}", env.backend, r.text);
        }
        let titles = |r: &kervan::testing::TestResponse| -> Vec<String> {
            r.body["posts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["title"].as_str().map(str::to_string))
                .collect()
        };

        let visitor = env.client.get(&format!("/api/users/{id}?with=posts")).await;
        assert_eq!(visitor.status, 200, "[{}] {}", env.backend, visitor.text);
        assert_eq!(titles(&visitor), ["Third post", "First post"], "[{}] published, newest first", env.backend);
        assert_eq!(visitor.body["posts"][0].get("body"), None, "the include's view hides the body");

        let admin = env.admin.get(&format!("/api/users/{id}?with=posts")).await;
        assert_eq!(titles(&admin), ["Third post", "Draft post", "First post"], "[{}] admins see drafts", env.backend);

        let plain = env.client.get(&format!("/api/users/{id}")).await;
        assert_eq!(plain.body.get("posts"), None, "nothing unless asked");
    })
    .await;
}

#[tokio::test]
async fn birthday_is_a_date_without_time_zone() {
    each_backend(|env| async move {
        let r = env
            .client
            .post("/api/users", json!({ "email": "b@b.co", "name": "Bea", "birthday": "1990-02-28" }))
            .await;
        assert_eq!((r.status, &r.body["birthday"]), (201, &json!("1990-02-28")), "[{}] {}", env.backend, r.text);
        let bad = env
            .client
            .post("/api/users", json!({ "email": "c@b.co", "name": "Cem", "birthday": "1990-02-30" }))
            .await;
        assert_eq!(bad.status, 400, "[{}] {}", env.backend, bad.text);
        assert_eq!(bad.body["errors"]["birthday"][0]["code"], "type.date", "[{}]", env.backend);
    })
    .await;
}

#[tokio::test]
async fn admins_import_users_in_bulk_with_the_sign_up_rules() {
    each_backend(|env| async move {
        let items = json!({ "items": [
            { "email": "Ada@Example.com", "name": "Ada" },
            { "email": "grace@example.com", "name": "Grace" },
        ] });
        assert_eq!(
            env.client
                .post("/api/users/bulk", items.clone())
                .await
                .status,
            401,
            "admins only"
        );

        let r = env.admin.post("/api/users/bulk", items).await;
        assert_eq!(r.status, 201, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["data"][0]["email"], "ada@example.com", "normalize_email ran per item");

        // The second item repeats the first one's email: `email_must_be_unique` sees the first
        // row, already written in the same transaction, and nothing is kept.
        let r = env
            .admin
            .post(
                "/api/users/bulk",
                json!({ "items": [
                    { "email": "linus@example.com", "name": "Linus" },
                    { "email": "LINUS@example.com", "name": "Linus 2" },
                ] }),
            )
            .await;
        assert_eq!(r.body["code"], "user.email_taken", "[{}] {}", env.backend, r.text);
        let list = env.admin.get("/api/users").await;
        assert_eq!(list.body["pagination"]["total"], 2, "[{}] the first item rolled back", env.backend);

        // Validation of every item comes first, by index.
        let r = env
            .admin
            .post(
                "/api/users/bulk",
                json!({ "items": [{ "email": "x@example.com", "name": "X" }, { "name": "No email" }] }),
            )
            .await;
        assert_eq!(r.status, 400);
        assert_eq!(r.body["items"]["1"]["email"][0]["code"], "required", "{}", r.text);
        assert!(r.body["items"].get("0").is_some(), "a one-letter name fails min(2): {}", r.text);
    })
    .await;
}

// docs:start test_policy
/// `users::policy`: a user changes their own row, an admin any row, a visitor none. `_can` on
/// `GET /users/{id}` tells the client which it is.
#[tokio::test]
async fn a_user_edits_only_their_own_row() {
    each_backend(|env| async move {
        let (ada, ada_id) = signed_in(&env, "ada@example.com").await;
        let (_, bob_id) = signed_in(&env, "bob@example.com").await;

        let r = ada
            .patch(&format!("/api/users/{ada_id}"), json!({ "name": "Ada L." }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", env.backend, r.text);

        let r = ada
            .patch(&format!("/api/users/{bob_id}"), json!({ "name": "Not Bob" }))
            .await;
        assert_eq!(r.status, 403, "[{}] {}", env.backend, r.text);
        assert_eq!(r.body["code"], "authorization.denied");
        assert_eq!(r.body["params"], json!({ "reason": "user.not_self", "action": "update" }));

        let r = env
            .client
            .patch(&format!("/api/users/{bob_id}"), json!({ "name": "x" }))
            .await;
        assert_eq!(r.status, 401, "[{}] a visitor", env.backend);
        let r = env
            .admin
            .patch(&format!("/api/users/{bob_id}"), json!({ "name": "Bob B." }))
            .await;
        assert_eq!(r.status, 200, "[{}] an admin", env.backend);

        assert_eq!(ada.get(&format!("/api/users/{ada_id}")).await.body["_can"], json!({ "update": true }));
        assert_eq!(ada.get(&format!("/api/users/{bob_id}")).await.body["_can"], json!({ "update": false }));
    })
    .await;
}
// docs:end test_policy
