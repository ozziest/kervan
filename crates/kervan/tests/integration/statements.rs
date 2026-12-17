//! The statement syntax: `.where_eq`, `paginate(PerPage)` with `.per_page`/`.max_per_page`,
//! soft delete written once (includes of the table follow it), and the startup errors of
//! statements left unfinished or wrong. On both backends.

use crate::common::schema::relations::USER_POSTS;
use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

const PAGES: PerPage = PerPage { default: 10, min: 1, max: 100 };

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");

    let users = api.resource("users", &users::TABLE);
    users.insert().fillable([users::EMAIL, users::NAME]);
    users
        .show()
        .include_spec(Include::new(USER_POSTS, View::raw(&posts::TABLE)).unlimited("test users have a few posts"));

    let posts = api.resource("posts", &posts::TABLE);
    posts.soft_delete(posts::DELETED_AT);
    posts.insert().fillable([posts::TITLE, posts::USER_ID]);
    posts.paginate(PAGES).per_page(2).max_per_page(3);
    posts.list_all().where_eq(posts::TITLE, "public");
    posts.show().where_eq(posts::TITLE, "public");
    posts
        .update()
        .fillable([posts::TITLE])
        .where_eq(posts::TITLE, "public");
    posts.delete();

    api.build().expect("build").test_client()
}

#[tokio::test]
async fn where_eq_narrows_every_request() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let user = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await;
        let user_id = user.body["id"].clone();
        let public = client
            .post("/api/posts", json!({ "title": "public", "user_id": user_id }))
            .await;
        let draft = client
            .post("/api/posts", json!({ "title": "draft", "user_id": user_id }))
            .await;
        let (public, draft) = (public.body["id"].clone(), draft.body["id"].clone());

        assert_eq!(client.get(&format!("/api/posts/{public}")).await.status, 200, "[{}]", t.name);
        assert_eq!(client.get(&format!("/api/posts/{draft}")).await.status, 404, "[{}] outside where_eq", t.name);
        let put = client
            .put(&format!("/api/posts/{draft}"), json!({ "title": "public" }))
            .await;
        assert_eq!(put.status, 404, "[{}] update cannot reach it either", t.name);

        let all = client.get("/api/posts/all").await;
        let titles: Vec<&str> = all
            .body
            .as_array()
            .map(|rows| rows.iter().filter_map(|r| r["title"].as_str()).collect())
            .unwrap_or_default();
        assert_eq!(titles, ["public"], "[{}] {}", t.name, all.text);
        t
    })
    .await;
}

#[tokio::test]
async fn per_page_and_max_per_page_replace_the_shared_rules() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        for n in 0..4 {
            client
                .post("/api/posts", json!({ "title": format!("p{n}") }))
                .await;
        }
        let page = client.get("/api/posts").await;
        assert_eq!(page.body["data"].as_array().map(Vec::len), Some(2), "[{}] {}", t.name, page.text);
        assert_eq!(client.get("/api/posts?per_page=3").await.status, 200);
        assert_eq!(client.get("/api/posts?per_page=4").await.status, 400, "[{}] above max_per_page", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn includes_skip_rows_deleted_by_the_related_resource() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let user = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await;
        let user_id = user.body["id"].clone();
        let kept = client
            .post("/api/posts", json!({ "title": "kept", "user_id": user_id }))
            .await;
        let gone = client
            .post("/api/posts", json!({ "title": "gone", "user_id": user_id }))
            .await;
        let deleted = client
            .delete(&format!("/api/posts/{}", gone.body["id"]))
            .await;
        assert_eq!(deleted.status, 204);

        let shown = client
            .get(&format!("/api/users/{user_id}?with=posts"))
            .await;
        assert_eq!(shown.body["posts"].as_array().map(Vec::len), Some(1), "[{}] {}", t.name, shown.text);
        assert_eq!(shown.body["posts"][0]["id"], kept.body["id"]);
        t
    })
    .await;
}

#[tokio::test]
async fn unfinished_or_wrong_statements_fail_at_startup() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.route(route::get("/health")); // KERVAN-E035: no handler
    let posts = api.resource("posts", &posts::TABLE);
    posts.show().where_eq(posts::TITLE, 5); // KERVAN-E024: wrong type
    posts.list_all().where_eq(users::NAME, "x"); // KERVAN-E024: another table
    let errors = api.build().err().expect("build must fail");
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(codes, ["KERVAN-E024", "KERVAN-E024", "KERVAN-E035"], "{errors}");
}
