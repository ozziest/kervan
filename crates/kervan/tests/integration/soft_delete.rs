//! `Resource::soft_delete` and `force_delete`, on both backends.

use std::sync::{Arc, Mutex};

use crate::common::schema::{ddl, notes, users};
use crate::common::{TestDb, each_backend};
use kervan::AfterDelete;
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

#[derive(Clone, Default)]
struct State {
    deleted_at_seen: Arc<Mutex<Option<Value>>>,
}

async fn remember_deleted_at(ctx: AfterDelete<State>) -> HookResult<AfterDelete<State>> {
    if let Ok(mut seen) = ctx.state.deleted_at_seen.lock() {
        *seen = ctx.item.get(notes::DELETED_AT).cloned();
    }
    Ok(ctx)
}

fn app(t: &TestDb) -> (kervan::BuiltApp<State>, TestClient, State) {
    let state = State::default();
    let resource = |api: &mut Api<_>| {
        let resource = api.resource("notes", &notes::TABLE);
        resource.soft_delete(notes::DELETED_AT);
        resource.insert().fillable([notes::TITLE]);
        resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        resource.list_all();
        resource.show();
        resource.update().fillable([notes::TITLE]);
        resource.patch().fillable([notes::TITLE]);
        resource.delete().after_delete(remember_deleted_at);
        resource.force_delete();
    };
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let app = {
        let mut api = Api::new(config, t.db.clone(), state.clone());
        api.prefix("/api");
        (resource)(&mut api);
        api.build().expect("build")
    };
    let client = app.test_client();
    (app, client, state)
}

async fn create(client: &TestClient, title: &str) -> i64 {
    client
        .post("/api/notes", json!({ "title": title }))
        .await
        .body["id"]
        .as_i64()
        .unwrap_or_default()
}

#[tokio::test]
async fn delete_hides_the_row_everywhere_but_keeps_it() {
    each_backend(ddl, |t| async move {
        let (_, client, state) = app(&t);
        let (kept, gone) = (create(&client, "kept").await, create(&client, "gone").await);
        let path = format!("/api/notes/{gone}");

        assert_eq!(client.delete(&path).await.status, 204, "[{}]", t.name);
        assert_eq!(t.count("notes").await, 2, "[{}] the row is still in the table", t.name);
        let seen = state
            .deleted_at_seen
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        assert!(seen.as_ref().is_some_and(Value::is_string), "[{}] after_delete sees deleted_at: {seen:?}", t.name);

        assert_eq!(client.get(&path).await.status, 404, "[{}] show", t.name);
        assert_eq!(client.put(&path, json!({ "title": "x" })).await.status, 404, "[{}] update", t.name);
        assert_eq!(client.patch(&path, json!({ "title": "x" })).await.status, 404, "[{}] patch", t.name);
        assert_eq!(client.delete(&path).await.status, 404, "[{}] a second delete", t.name);

        let page = client.get("/api/notes").await;
        assert_eq!(page.body["pagination"]["total"], 1, "[{}]", t.name);
        assert_eq!(page.body["data"][0]["id"], kept);
        let all = client.get("/api/notes/all").await;
        assert_eq!(all.body.as_array().map(Vec::len), Some(1), "[{}] {}", t.name, all.text);
        t
    })
    .await;
}

#[tokio::test]
async fn force_delete_removes_the_row_deleted_or_not() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = app(&t);
        let (soft, live) = (create(&client, "soft").await, create(&client, "live").await);
        assert_eq!(client.delete(&format!("/api/notes/{soft}")).await.status, 204);

        assert_eq!(
            client
                .delete(&format!("/api/notes/{soft}/force"))
                .await
                .status,
            204,
            "[{}]",
            t.name
        );
        assert_eq!(
            client
                .delete(&format!("/api/notes/{live}/force"))
                .await
                .status,
            204,
            "[{}]",
            t.name
        );
        assert_eq!(t.count("notes").await, 0, "[{}]", t.name);
        assert_eq!(
            client
                .delete(&format!("/api/notes/{live}/force"))
                .await
                .status,
            404,
            "[{}]",
            t.name
        );
        t
    })
    .await;
}

#[tokio::test]
async fn explain_shows_the_filter_and_the_soft_delete() {
    each_backend(ddl, |t| async move {
        let (app, client, _) = app(&t);
        let id = create(&client, "n").await;

        let detail = |method: &str, path: &str, step: &str| {
            app.routes()
                .into_iter()
                .find(|r| r.method == method && r.path == path)
                .and_then(|r| r.steps.into_iter().find(|s| s.label == step))
                .map(|s| s.detail)
                .unwrap_or_default()
        };
        assert_eq!(detail("GET", "/api/notes", "query.base"), "WHERE deleted_at IS NULL");
        assert_eq!(detail("GET", "/api/notes/{id}", "query.base"), "WHERE pk = {id} AND deleted_at IS NULL");
        assert_eq!(
            detail("DELETE", "/api/notes/{id}", "action.delete"),
            "UPDATE SET deleted_at = now() WHERE pk (soft delete)"
        );
        assert_eq!(detail("DELETE", "/api/notes/{id}/force", "query.base"), "WHERE pk = {id}");
        assert_eq!(detail("DELETE", "/api/notes/{id}/force", "action.delete"), "DELETE .. WHERE pk");

        // What runs is what explain says.
        let described = |method: &str, path: &str| {
            app.routes()
                .into_iter()
                .find(|r| r.method == method && r.path == path)
                .map(|r| r.step_labels())
                .unwrap_or_default()
        };
        let r = client.delete(&format!("/api/notes/{id}")).await;
        assert_eq!(r.steps(), described("DELETE", "/api/notes/{id}"), "[{}]", t.name);
        let r = client.delete(&format!("/api/notes/{id}/force")).await;
        assert_eq!(r.steps(), described("DELETE", "/api/notes/{id}/force"), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_wrong_soft_delete_setups() {
    // KERVAN-E010
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        let resource = api.resource("users", &users::TABLE);
        resource.force_delete();
        let resource = api.resource("by_name", &users::TABLE);
        resource.soft_delete(users::NAME);
        resource.show();
        let resource = api.resource("other", &users::TABLE);
        resource.soft_delete(notes::DELETED_AT);
        resource.show();
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(codes, ["KERVAN-E010", "KERVAN-E013", "KERVAN-E017"]);
    let text = errors.to_string();
    assert!(
        text.contains("soft_delete: users.name must be a nullable timestamp, but it is varchar(50) NOT NULL."),
        "{text}"
    );
    assert!(text.contains("force_delete needs soft delete"), "{text}");
}
