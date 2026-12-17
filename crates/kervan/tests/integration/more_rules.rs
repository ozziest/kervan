//! Rules that look past one field: `confirmed` (a key that is not a column), conditional
//! `required_*`, field comparisons, over HTTP on every backend.

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::rules::{confirmed, gt, min, required, required_without_all};
use kervan::testing::TestClient;
use serde_json::json;

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    api.resource("users", &users::TABLE)
        .insert()
        .fillable([users::EMAIL, users::NAME, users::AGE])
        .reject_unknown()
        .validation(
            Rules::new()
                // `name` stands in for a password here: what matters is the second key.
                .field(users::NAME, [required(), min(3), confirmed()])
                .field(users::AGE, [required_without_all([users::EMAIL])])
                .field(users::EMAIL, [required()]),
        );
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn confirmed_reads_the_confirmation_key_and_never_writes_it() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let mismatch = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "secret", "name_confirmation": "other" }))
            .await;
        assert_eq!(mismatch.status, 400, "[{}] {}", t.name, mismatch.text);
        assert_eq!(mismatch.body["errors"]["name"], json!([{ "code": "confirmed", "params": { "field": "name" }, "message": "The name confirmation does not match." }]));

        let missing = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "secret" }))
            .await;
        assert_eq!(missing.body["errors"]["name"][0]["code"], "confirmed", "[{}]", t.name);

        let ok = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "secret", "name_confirmation": "secret" }))
            .await;
        assert_eq!(ok.status, 201, "[{}] reject_unknown lets the confirmation key in: {}", t.name, ok.text);
        assert!(ok.body.get("name_confirmation").is_none());
        t
    })
    .await;
}

#[tokio::test]
async fn conditional_required_and_comparisons() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post("/api/users", json!({ "name": "Ada", "name_confirmation": "Ada" }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(
            r.body["errors"]["age"][0],
            json!({ "code": "required_without_all", "params": { "field": "age", "others": ["email"] }, "message": "The age field is required when none of email are present." })
        );
        t
    })
    .await;
}

#[tokio::test]
async fn a_rule_that_cannot_work_stops_the_build() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.resource("users", &users::TABLE)
        .insert()
        .fillable([users::AGE, users::NAME])
        .validation(
            Rules::new()
                .field(users::NAME, [kervan::rules::after("someday")])
                .field(users::AGE, [gt(users::ID)]),
        );
    let errors = api.build().err().expect("E004").to_string();
    assert!(errors.contains("KERVAN-E004") && errors.contains("someday"), "{errors}");
}
