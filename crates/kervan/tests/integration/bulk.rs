//! `bulk_insert`, `bulk_patch` and `bulk_delete`: one transaction, all or none, the single-row
//! rules and hooks once per item. On every backend.

use crate::common::schema::{ddl, notes, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::rules::{max, required};
use kervan::testing::TestClient;
use kervan::{AfterInsert, BeforeInsert, BeforeUpdate};
use serde_json::json;

/// The same hook `insert` takes: it runs once per item.
async fn lowercase_email(mut ctx: BeforeInsert<()>) -> HookResult<BeforeInsert<()>> {
    if let Some(email) = ctx.form.get(users::EMAIL).and_then(|v| v.as_str()) {
        let email = email.to_lowercase();
        ctx.form.set(users::EMAIL, email);
    }
    Ok(ctx)
}

/// Fails after the row of an item named `boom` was written: everything rolls back.
async fn refuse_boom(ctx: AfterInsert<()>) -> HookResult<AfterInsert<()>> {
    if ctx.item.get(users::NAME).and_then(|v| v.as_str()) == Some("boom") {
        return Err(ApiError::new(StatusCode::CONFLICT, "boom", "No booms.").into());
    }
    Ok(ctx)
}

/// Each row sees its own stored row: the name gets the row's old name appended.
async fn keep_old_name(mut ctx: BeforeUpdate<()>) -> HookResult<BeforeUpdate<()>> {
    let old = ctx
        .item
        .get(users::NAME)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let new = ctx
        .form
        .get(users::NAME)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    ctx.form.set(users::NAME, format!("{new} (was {old})"));
    Ok(ctx)
}

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let users = api.resource("users", &users::TABLE);
    users
        .bulk_insert()
        .max_items(3)
        .fillable([users::EMAIL, users::NAME, users::AGE])
        .validation(Rules::new().field(users::NAME, [required(), max(50)]))
        .timestamps(users::CREATED_AT, users::UPDATED_AT)
        .before_insert(lowercase_email)
        .after_insert(refuse_boom);
    users
        .bulk_patch()
        .max_items(10)
        .fillable([users::NAME, users::AGE])
        .validation(Rules::new().field(users::AGE, [required()]))
        .touch(users::UPDATED_AT)
        .before_patch(keep_old_name)
        .where_eq(users::EMAIL, "visible@example.com");
    users.bulk_delete().max_items(10);
    users.show();
    let notes = api.resource("notes", &notes::TABLE);
    notes.soft_delete(notes::DELETED_AT);
    notes
        .bulk_delete()
        .unlimited("test: the client sends a few ids");
    notes.bulk_force_delete().max_items(10);
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn bulk_insert_writes_every_item_with_the_hooks_once_each() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post(
                "/api/users/bulk",
                json!({ "items": [
                    { "email": "ADA@example.com", "name": "Ada", "age": 36 },
                    { "email": "Grace@example.com", "name": "Grace" },
                ] }),
            )
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let data = r.body["data"].as_array().cloned().unwrap_or_default();
        assert_eq!(data.len(), 2, "{}", r.text);
        assert_eq!(data[0]["email"], "ada@example.com", "the hook ran on the first item");
        assert_eq!(data[1]["email"], "grace@example.com", "and on the second");
        assert_eq!(data[0]["name"], "Ada", "the rows come back in the order of the items");
        assert!(!data[1]["created_at"].is_null(), "timestamps on every item");
        assert_ne!(data[0]["id"], data[1]["id"]);
        assert_eq!(t.count("users").await, 2);
        t
    })
    .await;
}

#[tokio::test]
async fn bulk_insert_writes_nothing_when_one_item_is_invalid() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post(
                "/api/users/bulk",
                json!({ "items": [
                    { "email": "a@example.com", "name": "Ada" },
                    { "email": "b@example.com" },
                    { "email": "c@example.com", "name": "C", "age": "old" },
                ] }),
            )
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "validation");
        assert_eq!(r.body["items"]["1"]["name"][0]["code"], "required", "{}", r.text);
        assert!(r.body["items"]["2"]["age"].is_array(), "a column type error, by item index: {}", r.text);
        assert!(r.body["items"].get("0").is_none(), "the valid item is not listed");
        assert_eq!(t.count("users").await, 0, "nothing written");

        // A hook that fails after some rows were written: the transaction rolls them back.
        let r = client
            .post(
                "/api/users/bulk",
                json!({ "items": [ { "email": "a@example.com", "name": "Ada" }, { "email": "b@example.com", "name": "boom" } ] }),
            )
            .await;
        assert_eq!(r.status, 409, "[{}] {}", t.name, r.text);
        assert_eq!(t.count("users").await, 0, "the first row was rolled back");
        t
    })
    .await;
}

#[tokio::test]
async fn bulk_bodies_are_checked_before_anything_runs() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let item = json!({ "email": "a@example.com", "name": "Ada" });
        let r = client
            .post("/api/users/bulk", json!({ "items": [item, item, item, item] }))
            .await;
        assert_eq!(r.status, 400, "{}", r.text);
        assert_eq!(r.body["code"], "bulk.too_many");
        assert_eq!(r.body["params"]["max"], 3);

        let r = client.post("/api/users/bulk", json!({ "items": [] })).await;
        assert_eq!(r.body["code"], "bulk.empty", "{}", r.text);

        let r = client.post("/api/users/bulk", json!([item])).await;
        assert_eq!(r.body["code"], "bulk.malformed", "{}", r.text);

        let r = client
            .post("/api/users/bulk", json!({ "items": [item, 5] }))
            .await;
        assert_eq!(r.body["code"], "bulk.malformed", "{}", r.text);
        assert_eq!(r.body["params"]["index"], 1);

        let r = client
            .delete_json("/api/users/bulk", json!({ "ids": ["x"] }))
            .await;
        assert_eq!(r.status, 400, "{}", r.text);
        assert_eq!(r.body["code"], "bulk.id_unacceptable");
        assert_eq!(r.body["params"]["index"], 0);

        let r = client
            .send_form(axum::http::Method::POST, "/api/users/bulk", "items=1")
            .await;
        assert_eq!(r.body["code"], "bulk.malformed", "a form body cannot hold a list: {}", r.text);

        // `bulk` is a fixed segment: it wins over `{id}`, so `GET /users/bulk` is not a show.
        assert_eq!(client.get("/api/users/bulk").await.status, 405);
        assert_eq!(client.get("/api/users/1").await.status, 404, "show still works");
        assert_eq!(t.count("users").await, 0);
        t
    })
    .await;
}

async fn seed(t: &TestDb) {
    t.exec(
        "INSERT INTO users (email, name, age) VALUES ('visible@example.com', 'One', 30);
         INSERT INTO users (email, name, age) VALUES ('visible@example.com', 'Two', NULL);
         INSERT INTO users (email, name, age) VALUES ('hidden@example.com', 'Three', 50)",
    )
    .await;
}

#[tokio::test]
async fn bulk_patch_is_all_or_none() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t);

        // Row 2 has no age: the rules see each stored row with `set` on top.
        let r = client
            .patch("/api/users/bulk", json!({ "ids": [1, 2], "set": { "name": "New" } }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["items"]["2"]["age"][0]["code"], "required", "keyed by id: {}", r.text);
        assert!(r.body["items"].get("1").is_none());

        // Row 3 is outside `where_eq`, row 9 does not exist: 404 naming both, nothing written.
        let r = client
            .patch("/api/users/bulk", json!({ "ids": [1, 3, 9], "set": { "name": "New", "age": 1 } }))
            .await;
        assert_eq!(r.status, 404, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "item.not_found");
        assert_eq!(r.body["params"]["missing"], json!([3, 9]));
        assert_eq!(client.get("/api/users/1").await.body["name"], "One", "nothing written");

        let r = client
            .patch("/api/users/bulk", json!({ "ids": [2, 1, 2], "set": { "name": "New", "age": 7 } }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let data = r.body["data"].as_array().cloned().unwrap_or_default();
        assert_eq!(data.len(), 2, "a repeated id counts once: {}", r.text);
        assert_eq!(data[0]["id"], 2, "in the order of ids");
        assert_eq!(data[0]["name"], "New (was Two)", "the hook saw row 2 as stored");
        assert_eq!(data[1]["name"], "New (was One)", "and row 1 as stored");
        assert_eq!(data[1]["age"], 7);
        assert!(!data[0]["updated_at"].is_null(), "touch");
        assert_eq!(client.get("/api/users/3").await.body["age"], 50, "row 3 untouched");
        t
    })
    .await;
}

#[tokio::test]
async fn bulk_delete_deletes_or_soft_deletes_every_row() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        t.exec("INSERT INTO notes (title) VALUES ('a'); INSERT INTO notes (title) VALUES ('b'); INSERT INTO notes (title) VALUES ('c')")
            .await;
        let client = app(&t);

        let r = client.delete_json("/api/users/bulk", json!({ "ids": [1, 99] })).await;
        assert_eq!(r.status, 404, "{}", r.text);
        assert_eq!(r.body["params"]["missing"], json!([99]));
        assert_eq!(t.count("users").await, 3, "nothing deleted");

        let r = client.delete_json("/api/users/bulk", json!({ "ids": [1, 3] })).await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body, json!({ "deleted": 2 }));
        assert_eq!(t.count("users").await, 1);

        let r = client.delete_json("/api/notes/bulk", json!({ "ids": [1, 2] })).await;
        assert_eq!(r.body, json!({ "deleted": 2 }), "[{}] {}", t.name, r.text);
        assert_eq!(t.count("notes").await, 3, "soft delete keeps the rows");

        let r = client.delete_json("/api/notes/bulk", json!({ "ids": [2, 3] })).await;
        assert_eq!(r.status, 404, "an already soft-deleted row is not found: {}", r.text);
        assert_eq!(r.body["params"]["missing"], json!([2]));

        let r = client.delete_json("/api/notes/bulk/force", json!({ "ids": [2, 3, 9] })).await;
        assert_eq!(r.status, 404, "{}", r.text);
        assert_eq!(r.body["params"]["missing"], json!([9]));
        assert_eq!(t.count("notes").await, 3, "nothing deleted");

        // A soft-deleted row (2) and a live one (3), both deleted for real.
        let r = client.delete_json("/api/notes/bulk/force", json!({ "ids": [2, 3] })).await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body, json!({ "deleted": 2 }));
        assert_eq!(t.count("notes").await, 1, "force delete removes the rows");
        t
    })
    .await;
}

#[tokio::test]
async fn startup_refuses_bulk_force_delete_without_soft_delete() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let users = api.resource("users", &users::TABLE);
    users.bulk_force_delete().max_items(5); // E013: no soft delete
    let errors = api.build().err().expect("build must fail");
    assert_eq!(errors.codes(), ["KERVAN-E013"], "{errors}");
    assert!(
        errors
            .to_string()
            .contains("bulk_force_delete needs soft delete"),
        "{errors}"
    );
}

#[tokio::test]
async fn startup_refuses_bulk_endpoints_without_a_limit() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let users = api.resource("users", &users::TABLE);
    users.bulk_insert().fillable([users::NAME]); // E107: no limit
    users.bulk_patch().fillable([users::NAME]).max_items(0); // E107: out of range
    users.bulk_delete().max_items(5).unlimited("both"); // E107: both
    let people = api.resource("people", &users::TABLE);
    people.bulk_delete().unlimited(" "); // E107: no reason
    let errors = api.build().err().expect("build must fail");
    assert_eq!(errors.codes(), ["KERVAN-E107"; 4], "{errors}");
}
