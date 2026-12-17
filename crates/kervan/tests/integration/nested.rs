//! Nested resources (`Resource::under`), on both backends.

use crate::common::schema::relations::USER_POSTS;
use crate::common::schema::{comments, ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

fn user_parent() -> Parent {
    Parent::new("users", users::ID)
        .param("user_id")
        .link(posts::USER_ID)
}

fn app(t: &TestDb) -> (kervan::BuiltApp<()>, TestClient) {
    let user_posts = |api: &mut Api<_>| {
        let resource = api.resource("posts", &posts::TABLE);
        resource.under(user_parent());
        resource.insert().fillable([posts::TITLE]);
        resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        resource.list_all();
        resource.show();
        resource.update().fillable([posts::TITLE]);
        resource.patch().fillable([posts::TITLE]);
        resource.delete();
    };
    let post_comments = |api: &mut Api<_>| {
        let resource = api.resource("comments", &comments::TABLE);
        resource.under(Parent::from_relation(USER_POSTS, "users").param("user_id"));
        resource.under(
            Parent::new("posts", posts::ID)
                .param("post_id")
                .link(comments::POST_ID)
                .soft_delete(posts::DELETED_AT),
        );
        resource.insert().fillable([comments::BODY]);
        resource.paginate(PerPage { default: 10, min: 10, max: 10 });
    };
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let app = {
        let mut api = Api::new(config, t.db.clone(), ());
        api.prefix("/api");
        let resource = api.resource("users", &users::TABLE);
        resource.insert().fillable([users::EMAIL, users::NAME]);
        (user_posts)(&mut api);
        (post_comments)(&mut api);
        api.build().expect("build")
    };
    let client = app.test_client();
    (app, client)
}

async fn user(client: &TestClient, email: &str) -> i64 {
    client
        .post("/api/users", json!({ "email": email, "name": "U" }))
        .await
        .body["id"]
        .as_i64()
        .unwrap_or_default()
}

#[tokio::test]
async fn the_url_decides_the_parent() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let (ada, bob) = (user(&client, "ada@x.io").await, user(&client, "bob@x.io").await);

        let r = client
            .post(&format!("/api/users/{ada}/posts"), json!({ "title": "Hi", "user_id": bob }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["user_id"], ada, "[{}] the body cannot choose the parent", t.name);
        let post = r.body["id"].as_i64().unwrap_or_default();
        client
            .post(&format!("/api/users/{bob}/posts"), json!({ "title": "Bob's" }))
            .await;

        let ada_posts = client.get(&format!("/api/users/{ada}/posts")).await;
        assert_eq!(ada_posts.body["pagination"]["total"], 1, "[{}]", t.name);
        let all = client.get(&format!("/api/users/{ada}/posts/all")).await;
        assert_eq!(all.body.as_array().map(Vec::len), Some(1), "[{}]", t.name);
        assert_eq!(
            client
                .get(&format!("/api/users/{ada}/posts/{post}"))
                .await
                .status,
            200
        );

        // Ada's post through Bob's URL does not exist.
        let other = format!("/api/users/{bob}/posts/{post}");
        assert_eq!(client.get(&other).await.status, 404, "[{}] show", t.name);
        assert_eq!(client.put(&other, json!({ "title": "x" })).await.status, 404, "[{}] update", t.name);
        assert_eq!(client.patch(&other, json!({ "title": "x" })).await.status, 404, "[{}] patch", t.name);
        assert_eq!(client.delete(&other).await.status, 404, "[{}] delete", t.name);
        assert_eq!(t.count("posts").await, 2);
        t
    })
    .await;
}

#[tokio::test]
async fn a_missing_or_malformed_parent_stops_the_request() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let r = client.get("/api/users/404/posts").await;
        assert_eq!(
            (r.status, &r.body["code"], &r.body["params"]),
            (404, &json!("item.not_found"), &json!({ "table": "users" })),
            "[{}]",
            t.name
        );
        let r = client
            .post("/api/users/404/posts", json!({ "title": "Hi" }))
            .await;
        assert_eq!(r.status, 404, "[{}]", t.name);
        assert_eq!(t.count("posts").await, 0);
        let r = client.get("/api/users/abc/posts").await;
        assert_eq!((r.status, &r.body["params"]), (400, &json!({ "param": "user_id" })), "[{}]", t.name);
        assert_eq!(r.body["code"], "param.unacceptable");
        t
    })
    .await;
}

#[tokio::test]
async fn every_level_must_belong_to_the_one_before() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let (ada, bob) = (user(&client, "ada@x.io").await, user(&client, "bob@x.io").await);
        let post = client
            .post(&format!("/api/users/{ada}/posts"), json!({ "title": "Hi" }))
            .await
            .body["id"]
            .clone();

        let ok = client
            .post(&format!("/api/users/{ada}/posts/{post}/comments"), json!({ "body": "Nice" }))
            .await;
        assert_eq!((ok.status, &ok.body["post_id"]), (201, &post), "[{}] {}", t.name, ok.text);

        let r = client
            .post(&format!("/api/users/{bob}/posts/{post}/comments"), json!({ "body": "x" }))
            .await;
        assert_eq!((r.status, &r.body["params"]), (404, &json!({ "table": "posts" })), "[{}]", t.name);

        // A soft-deleted parent is gone too.
        t.exec(&format!(
            "UPDATE posts SET deleted_at = '{}' WHERE id = {post}",
            if t.is_mysql() { "2026-01-01 00:00:00" } else { "2026-01-01T00:00:00Z" }
        ))
        .await;
        let r = client
            .get(&format!("/api/users/{ada}/posts/{post}/comments"))
            .await;
        assert_eq!(r.status, 404, "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn explain_shows_the_check_the_filter_and_the_binding() {
    each_backend(ddl, |t| async move {
        let (app, client) = app(&t);
        let route = |method: &str, path: &str| {
            app.routes()
                .into_iter()
                .find(|r| r.method == method && r.path == path)
                .expect("route")
        };
        let detail = |method: &str, path: &str, step: &str| {
            route(method, path)
                .steps
                .into_iter()
                .find(|s| s.label == step)
                .map(|s| s.detail)
                .unwrap_or_default()
        };
        let items = "/api/users/{user_id}/posts";
        assert_eq!(detail("GET", items, "parents.check"), "users.id = {user_id}");
        assert_eq!(detail("GET", items, "query.base"), "WHERE user_id = {user_id}");
        assert_eq!(detail("POST", items, "form.bind_parent"), "posts.user_id = {user_id}");
        let nested = "/api/users/{user_id}/posts/{post_id}/comments";
        assert_eq!(
            detail("POST", nested, "parents.check"),
            "users.id = {user_id} · posts.id = {post_id} AND posts.deleted_at IS NULL AND posts.user_id = {user_id}"
        );

        let ada = user(&client, "ada@x.io").await;
        let base = format!("/api/users/{ada}/posts");
        let r = client.post(&base, json!({ "title": "Hi" })).await;
        assert_eq!(r.steps(), route("POST", items).step_labels(), "[{}] insert", t.name);
        let r = client.get(&base).await;
        assert_eq!(r.steps(), route("GET", items).step_labels(), "[{}] paginate", t.name);
        let id = client.get(&base).await.body["data"][0]["id"]
            .as_i64()
            .unwrap_or_default();
        let r = client
            .patch(&format!("{base}/{id}"), json!({ "title": "Hey" }))
            .await;
        assert_eq!(r.steps(), route("PATCH", &format!("{items}/{{id}}")).step_labels(), "[{}] patch", t.name);
        let r = client.delete(&format!("{base}/{id}")).await;
        assert_eq!(r.steps(), route("DELETE", &format!("{items}/{{id}}")).step_labels(), "[{}] delete", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_incomplete_or_unsafe_nesting() {
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        let resource = api.resource("a", &posts::TABLE);
        resource.under(Parent::new("users", users::ID));
        resource.show();
        let resource = api.resource("b", &posts::TABLE);
        resource.under(
            Parent::new("users", users::ID)
                .param("id")
                .link(posts::USER_ID),
        );
        resource.show();
        let resource = api.resource("c", &posts::TABLE);
        resource.under(
            Parent::new("users", users::ID)
                .param("user_id")
                .link(comments::POST_ID),
        );
        resource.show();
        let resource = api.resource("d", &posts::TABLE);
        resource.under(user_parent().soft_delete(posts::DELETED_AT));
        resource.insert().fillable([posts::TITLE, posts::USER_ID]);
        resource.patch().fillable([posts::USER_ID]);
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(
        codes,
        ["KERVAN-E010", "KERVAN-E017", "KERVAN-E018", "KERVAN-E018", "KERVAN-E018", "KERVAN-E019", "KERVAN-E019"],
        "{errors}"
    );
    let text = errors.to_string();
    assert!(text.contains("param `id` is used twice in this path."), "{text}");
    assert!(text.contains("link comments.post_id does not belong to table posts."), "{text}");
    assert!(text.contains("posts.user_id is the parent link of this nested resource"), "{text}");
}
