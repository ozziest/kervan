//! `patch` (PATCH): rules see the current row merged with the sent fields; only the sent
//! fillable fields are written. On both backends.

use std::sync::{Arc, Mutex};

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::rules::{between, integer, max, min, required};
use kervan::testing::TestClient;
use kervan::{AfterUpdate, BeforeUpdate};
use serde_json::json;

#[derive(Clone, Default)]
struct State {
    seen_form_keys: Arc<Mutex<Vec<String>>>,
}

async fn remember_form_keys(ctx: BeforeUpdate<State>) -> HookResult<BeforeUpdate<State>> {
    if let Ok(mut keys) = ctx.state.seen_form_keys.lock() {
        *keys = ctx.form.keys().map(str::to_string).collect();
    }
    Ok(ctx)
}

async fn refuse_minors(ctx: AfterUpdate<State>) -> HookResult<AfterUpdate<State>> {
    match ctx.item.opt_i64(users::AGE)? {
        Some(age) if age < 18 => Err(ApiError::bad_request("age.too_young", "Too young.").into()),
        _ => Ok(ctx),
    }
}

fn rules() -> Rules {
    Rules::new()
        .field(users::NAME, [required(), min(2), max(50)])
        .field(users::AGE, [integer(), between(13, 130)])
}

fn app(t: &TestDb) -> (TestClient, State) {
    let state = State::default();
    let resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::EMAIL, users::NAME, users::AGE]);
        resource
            .update()
            .fillable([users::NAME, users::AGE])
            .validation(rules());
        resource
            .patch()
            .transaction()
            .fillable([users::NAME, users::AGE])
            .validation(rules())
            .touch(users::UPDATED_AT)
            .before_patch(remember_form_keys)
            .after_patch(refuse_minors);
    };
    let app = {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), state.clone());
        api.prefix("/api");
        (resource)(&mut api);
        api.build().expect("build")
    };
    (app.test_client(), state)
}

async fn create(client: &TestClient) -> (i64, Value) {
    let r = client
        .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada", "age": 36 }))
        .await;
    (r.body["id"].as_i64().unwrap_or_default(), r.body)
}

#[tokio::test]
async fn a_required_field_does_not_have_to_be_sent_again() {
    each_backend(ddl, |t| async move {
        let (client, _) = app(&t);
        let (id, _) = create(&client).await;
        let path = format!("/api/users/{id}");

        // PUT validates the sent form only, so `name` is missing there.
        let put = client.put(&path, json!({ "age": 40 })).await;
        assert_eq!(put.status, 400, "[{}] {}", t.name, put.text);
        assert_eq!(put.body["errors"]["name"][0]["code"], "required");

        // PATCH validates the row merged with the form: `name` comes from the row.
        let r = client.patch(&path, json!({ "age": 40 })).await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!((&r.body["name"], &r.body["age"]), (&json!("Ada"), &json!(40)));
        t
    })
    .await;
}

#[tokio::test]
async fn only_sent_fillable_fields_are_written() {
    each_backend(ddl, |t| async move {
        let (client, state) = app(&t);
        let (id, before) = create(&client).await;

        let r = client
            .patch(&format!("/api/users/{id}"), json!({ "name": "Ada L.", "email": "not@fillable.io", "id": 5 }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["name"], "Ada L.");
        assert_eq!(
            (&r.body["email"], &r.body["age"], &r.body["id"]),
            (&before["email"], &before["age"], &before["id"])
        );
        assert!(r.body["updated_at"].is_string(), "touch ran: {}", r.body);

        let keys = state
            .seen_form_keys
            .lock()
            .map(|k| k.clone())
            .unwrap_or_default();
        assert_eq!(keys, ["name", "updated_at"], "[{}] before_patch sees only what will be written", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn rules_and_types_still_apply() {
    each_backend(ddl, |t| async move {
        let (client, _) = app(&t);
        let (id, _) = create(&client).await;
        let path = format!("/api/users/{id}");

        let r = client.patch(&path, json!({ "name": "A" })).await;
        assert_eq!(r.body["errors"]["name"][0]["message"], "The name must be at least 2 characters.", "[{}]", t.name);

        let r = client.patch(&path, json!({ "age": "old" })).await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert!(
            r.body["errors"]["age"]
                .as_array()
                .is_some_and(|m| !m.is_empty()),
            "{}",
            r.body
        );

        let r = client.patch(&path, json!({ "name": null })).await;
        assert_eq!(r.body["errors"]["name"][0]["code"], "required", "[{}] null replaces the row value", t.name);

        assert_eq!(
            client
                .patch("/api/users/999", json!({ "age": 20 }))
                .await
                .status,
            404
        );
        t
    })
    .await;
}

#[tokio::test]
async fn a_failing_after_patch_hook_rolls_back() {
    each_backend(ddl, |t| async move {
        let (client, _) = app(&t);
        let (id, _) = create(&client).await;
        let path = format!("/api/users/{id}");

        let r = client.patch(&path, json!({ "age": 15 })).await;
        assert_eq!((r.status, r.body["code"].as_str()), (400, Some("age.too_young")), "[{}]", t.name);
        assert_eq!(client.patch(&path, json!({})).await.body["age"], 36, "[{}] the UPDATE was rolled back", t.name);
        t
    })
    .await;
}
