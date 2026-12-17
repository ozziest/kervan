//! `patch_where` and `delete_where`: the rows come from `?q=`, then the bulk flow runs.

use crate::common::schema::{ddl, notes, posts, relations, users};
use crate::common::{TestDb, each_backend};
use crate::query::urlencode;
use kervan::prelude::*;
use kervan::rules::required;
use kervan::testing::TestClient;
use serde_json::json;

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let users = api.resource("users", &users::TABLE);
    users
        .patch_where()
        .filter(users::AGE, Ops::COMPARE)
        .require_filter()
        .max_items(2)
        .fillable([users::NAME, users::AGE])
        .validation(Rules::new().field(users::AGE, [required()]));
    users
        .delete_where()
        .filter(users::AGE, Ops::COMPARE)
        .where_eq(users::EMAIL, "visible@example.com")
        .max_items(10);
    users.show();
    let notes = api.resource("notes", &notes::TABLE);
    notes.soft_delete(notes::DELETED_AT);
    notes
        .delete_where()
        .filter(notes::TITLE, Ops::TEXT)
        .require_filter()
        .max_items(10);
    let posts = api.resource("posts", &posts::TABLE);
    posts
        .delete_where()
        .filter_related(relations::POST_AUTHOR, users::NAME, [Op::Eq])
        .require_filter()
        .max_items(10);
    api.build().expect("build").test_client()
}

async fn seed(t: &TestDb) {
    t.exec(
        "INSERT INTO users (email, name, age) VALUES ('visible@example.com', 'One', 30);
         INSERT INTO users (email, name, age) VALUES ('visible@example.com', 'Two', 40);
         INSERT INTO users (email, name, age) VALUES ('hidden@example.com', 'Three', 50);
         INSERT INTO users (email, name, age) VALUES ('visible@example.com', 'Four', NULL);
         INSERT INTO notes (title) VALUES ('old a'); INSERT INTO notes (title) VALUES ('old b');
         INSERT INTO notes (title) VALUES ('new');
         INSERT INTO posts (title, user_id) VALUES ('p1', 1); INSERT INTO posts (title, user_id) VALUES ('p2', 3);
         INSERT INTO posts (title, user_id) VALUES ('p3', 1)",
    )
    .await;
}

fn q(filter: &str) -> String {
    format!("q={}", urlencode(filter))
}

#[tokio::test]
async fn patch_where_writes_every_matching_row_or_none() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t);

        let r = client.patch("/api/users", json!({ "name": "X" })).await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "filter.required");

        // Three rows are over 25: more than max_items(2), nothing written.
        let r = client
            .patch(&format!("/api/users?{}", q(r#"{"age.$gt":25}"#)), json!({ "name": "X" }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "bulk.too_many");
        assert_eq!(r.body["params"]["max"], 2);

        let r = client
            .patch(&format!("/api/users?{}", q(r#"{"age.$gte":40}"#)), json!({ "name": "Old" }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let names: Vec<&str> = r.body["data"]
            .as_array()
            .map(|rows| rows.iter().filter_map(|row| row["name"].as_str()).collect())
            .unwrap_or_default();
        assert_eq!(names, ["Old", "Old"]);
        assert_eq!(client.get("/api/users/1").await.body["name"], "One", "row 1 untouched");

        let r = client
            .patch(&format!("/api/users?{}", q(r#"{"age.$gt":99}"#)), json!({ "name": "Nobody" }))
            .await;
        assert_eq!(r.body, json!({ "data": [] }), "no match is no write: {}", r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn delete_where_keeps_where_eq_soft_delete_and_related_filters() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t);

        let r = client
            .delete(&format!("/api/posts?{}", q(r#"{"author.name":"One"}"#)))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body, json!({ "deleted": 2 }), "by a column of the related table");

        // The where_eq holds: row 3 (hidden) is over 30 too, but stays.
        let r = client
            .delete(&format!("/api/users?{}", q(r#"{"age.$gte":30}"#)))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body, json!({ "deleted": 2 }));
        assert_eq!(t.count("users").await, 2);

        let r = client
            .delete(&format!("/api/notes?{}", q(r#"{"title.$like":"old*"}"#)))
            .await;
        assert_eq!(r.body, json!({ "deleted": 2 }), "[{}] {}", t.name, r.text);
        assert_eq!(t.count("notes").await, 3, "soft delete keeps the rows");
        let r = client
            .delete(&format!("/api/notes?{}", q(r#"{"title.$like":"old*"}"#)))
            .await;
        assert_eq!(r.body, json!({ "deleted": 0 }), "soft-deleted rows are not matched again");

        let r = client.delete("/api/notes?q={}").await;
        assert_eq!(r.status, 400, "an empty filter reaches no row: {}", r.text);

        t
    })
    .await;
}

#[tokio::test]
async fn startup_refuses_filters_on_id_endpoints_and_unbounded_filtered_writes() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let users = api.resource("users", &users::TABLE);
    users.bulk_delete().max_items(5).require_filter(); // E115
    users.patch_where().fillable([users::NAME]).max_items(5); // E116: no filter, no where_eq
    users
        .delete_where()
        .filter(users::AGE, [Op::Eq])
        .max_items(5); // E116: filter, but not required
    let errors = api.build().err().expect("build must fail");
    assert_eq!(errors.codes(), ["KERVAN-E115", "KERVAN-E116", "KERVAN-E116"], "{errors}");
}
