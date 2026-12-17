//! `upsert`: one `INSERT .. ON CONFLICT .. DO UPDATE`, 201 for a new row and 200 for an
//! existing one, on both backends.

use crate::common::schema::{ddl, notes, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::rules::{max, required};
use kervan::testing::TestClient;
use serde_json::json;

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let users = api.resource("users", &users::TABLE);
    users
        .upsert()
        .fillable([users::EMAIL, users::NAME, users::AGE])
        .validation(Rules::new().field(users::NAME, [required(), max(50)]))
        .conflict_on([users::EMAIL])
        .timestamps(users::CREATED_AT, users::UPDATED_AT)
        .transaction();
    users.show();
    api.build().expect("build").test_client()
}

async fn unique_email(t: &TestDb) {
    t.exec("CREATE UNIQUE INDEX users_email ON users (email)")
        .await;
}

#[tokio::test]
async fn creates_then_updates_the_same_row() {
    each_backend(ddl, |t| async move {
        unique_email(&t).await;
        let client = app(&t);

        let created = client
            .put("/api/users", json!({ "email": "ada@example.com", "name": "Ada", "age": 36 }))
            .await;
        assert_eq!(created.status, 201, "[{}] {}", t.name, created.text);
        let id = created.body["id"].clone();
        let created_at = created.body["created_at"].clone();

        let updated = client
            .put("/api/users", json!({ "email": "ada@example.com", "name": "Ada L." }))
            .await;
        assert_eq!(updated.status, 200, "[{}] {}", t.name, updated.text);
        assert_eq!(updated.body["id"], id, "the same row");
        assert_eq!(updated.body["name"], "Ada L.");
        assert_eq!(updated.body["age"], 36, "a column not sent keeps its value");
        assert_eq!(updated.body["created_at"], created_at, "the created time is kept");
        assert_eq!(t.count("users").await, 1);
        t
    })
    .await;
}

#[tokio::test]
async fn the_conflict_columns_must_be_sent_and_the_rules_run() {
    each_backend(ddl, |t| async move {
        unique_email(&t).await;
        let client = app(&t);
        let missing = client.put("/api/users", json!({ "name": "Ada" })).await;
        assert_eq!(missing.status, 400, "[{}] {}", t.name, missing.text);
        assert_eq!(missing.body["errors"]["email"][0]["code"], "required");

        let invalid = client
            .put("/api/users", json!({ "email": "ada@example.com" }))
            .await;
        assert_eq!(invalid.status, 400, "[{}] {}", t.name, invalid.text);
        assert_eq!(t.count("users").await, 0);
        t
    })
    .await;
}

#[tokio::test]
async fn startup_refuses_upserts_that_cannot_be_safe() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.resource("users", &users::TABLE)
        .upsert()
        .fillable([users::NAME]); // KERVAN-E036: no conflict_on
    api.resource("people", &users::TABLE)
        .upsert()
        .fillable([users::NAME])
        .conflict_on([users::EMAIL]); // KERVAN-E036: not fillable
    let notes = api.resource("notes", &notes::TABLE);
    notes.soft_delete(notes::DELETED_AT);
    notes
        .upsert()
        .fillable([notes::TITLE])
        .conflict_on([notes::TITLE]); // KERVAN-E037: soft delete
    let user_posts = api.resource("posts", &posts::TABLE);
    user_posts.under(
        Parent::new("users", users::ID)
            .param("user_id")
            .link(posts::USER_ID),
    );
    user_posts
        .upsert()
        .fillable([posts::TITLE])
        .conflict_on([posts::TITLE]); // KERVAN-E037: nested
    let errors = api.build().err().expect("build must fail");
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(codes, ["KERVAN-E036", "KERVAN-E036", "KERVAN-E037", "KERVAN-E037"], "{errors}");
}
