//! `update()` / `patch()` with `.nested(..)`: `.replace()`, `.append()`, `.sync()`,
//! `before_remove`, the related table's delete / update policies, and the same `Nested` used on
//! insert and patch. Tables and hooks from `nested_server_values`. On every backend.

use crate::common::{TestDb, codes, each_backend};
use crate::nested_server_values::{
    AppState, ITEMS, RESIDENTS, ddl, is_uuid, items, people, residents, seed, stamp_item, stamp_resident, tasks,
};
use kervan::app::BuiltApp;
use kervan::prelude::*;
use kervan::{AfterUpdate, BeforeInsert, NestedRows};
use serde_json::{Value, json};

/// Items with the label `keep` survive a replace; `locked` stops it.
async fn guard_items(mut ctx: NestedRows<AppState>) -> HookResult<NestedRows<AppState>> {
    if ctx
        .rows
        .iter()
        .any(|r| r.opt_str(items::LABEL).ok().flatten() == Some("locked"))
    {
        return Err(ctx.field_error("checklist.locked", "A locked item cannot be removed."));
    }
    ctx.rows
        .retain(|r| r.opt_str(items::LABEL).ok().flatten() != Some("keep"));
    Ok(ctx)
}

async fn org(mut ctx: BeforeInsert<AppState>) -> HookResult<BeforeInsert<AppState>> {
    ctx.form.set(tasks::ORG, ctx.state.org.clone());
    Ok(ctx)
}

/// What the request changed, in the response.
async fn report(mut ctx: AfterUpdate<AppState>) -> HookResult<AfterUpdate<AppState>> {
    let (written, removed) = (ctx.nested("checklist").len(), ctx.removed("checklist").len());
    ctx.item.set_extra("written", written);
    ctx.item.set_extra("removed", removed);
    Ok(ctx)
}

/// One definition, on insert and on patch.
fn checklist(change: fn(Nested<AppState>) -> Nested<AppState>) -> Nested<AppState> {
    change(
        Nested::has_many(ITEMS, View::raw(&items::TABLE))
            .create([items::LABEL])
            .key(Key::uuid_v7())
            .position(items::SORT_ORDER)
            .before_each(stamp_item)
            .before_remove(guard_items)
            .max_items(10),
    )
}

fn residents_nested(change: fn(Nested<AppState>) -> Nested<AppState>) -> Nested<AppState> {
    change(
        Nested::through(RESIDENTS, View::raw(&people::TABLE))
            .link()
            .pivot(&residents::TABLE)
            .key(Key::uuid_v7())
            .before_each(stamp_resident)
            .max_items(10),
    )
}

fn app(t: &TestDb, items_change: fn(Nested<AppState>) -> Nested<AppState>, steps_header: bool) -> BuiltApp<AppState> {
    let config = AppConfig { steps_header, ..AppConfig::default() };
    let mut api = Api::new(config, t.db.clone(), AppState { org: "acme".into() });
    api.prefix("/api");
    let r = api.resource("tasks", &tasks::TABLE);
    r.insert()
        .fillable([tasks::TITLE, tasks::PER_PERSON])
        .key(Key::uuid_v7())
        .before_insert(org)
        .nested(checklist(items_change))
        .nested(residents_nested(Nested::replace));
    r.patch()
        .fillable([tasks::TITLE])
        .nested(checklist(items_change))
        .nested(residents_nested(Nested::replace))
        .after_patch(report);
    r.update()
        .fillable([tasks::TITLE, tasks::PER_PERSON])
        .nested(residents_nested(Nested::append));
    api.resource("task_items", &items::TABLE).list_all();
    api.resource("task_residents", &residents::TABLE).list_all();
    api.build().expect("build")
}

async fn create(client: &kervan::testing::TestClient, labels: &[&str], people: &[i64]) -> Value {
    let checklist: Vec<Value> = labels.iter().map(|l| json!({ "label": l })).collect();
    let r = client
        .post("/api/tasks", json!({ "title": "T", "per_person": false, "checklist": checklist, "residents": people }))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    r.body
}

fn labels(body: &Value) -> Vec<String> {
    body.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["label"].as_str().map(str::to_string))
        .collect()
}

async fn stored_labels(client: &kervan::testing::TestClient) -> Vec<String> {
    let mut found = labels(&client.get("/api/task_items/all").await.body);
    found.sort();
    found
}

#[tokio::test]
async fn replace_takes_the_place_of_the_stored_rows() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t, Nested::replace, false).test_client();
        let task = create(&client, &["a", "keep", "b"], &[1]).await;
        let id = task["id"].as_str().unwrap_or_default().to_string();

        let r = client
            .patch(
                &format!("/api/tasks/{id}"),
                json!({ "checklist": [{ "label": "x" }, { "label": "y" }], "residents": [2] }),
            )
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(labels(&r.body["checklist"]), ["x", "y"], "[{}] {}", t.name, r.text);
        assert_eq!(
            (r.body["written"].clone(), r.body["removed"].clone()),
            (json!(2), json!(2)),
            "[{}] after_patch",
            t.name
        );
        for (i, item) in r.body["checklist"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            assert!(is_uuid(&item["id"]) && item["org"] == "acme" && item["sort_order"] == i, "[{}] {item}", t.name);
        }
        assert_eq!(stored_labels(&client).await, ["keep", "x", "y"], "[{}] before_remove kept one", t.name);
        let links = client.get("/api/task_residents/all").await.body;
        let people: Vec<&Value> = links
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| &l["person_id"])
            .collect();
        assert_eq!(people, [&json!(2)], "[{}] the links were replaced", t.name);
        assert!(links[0]["org"] == "acme" && is_uuid(&links[0]["id"]), "[{}] {links}", t.name);

        // A relation the body does not send stays as it is.
        let r = client
            .patch(&format!("/api/tasks/{id}"), json!({ "title": "Renamed" }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert!(r.body.get("checklist").is_none(), "[{}] {}", t.name, r.text);
        assert_eq!(stored_labels(&client).await, ["keep", "x", "y"], "[{}]", t.name);
        assert_eq!(t.count("task_residents").await, 1, "[{}]", t.name);

        // An empty list removes every stored row (but the kept one).
        let r = client
            .patch(&format!("/api/tasks/{id}"), json!({ "checklist": [] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(stored_labels(&client).await, ["keep"], "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn before_remove_can_refuse_and_everything_rolls_back() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t, Nested::replace, false).test_client();
        let task = create(&client, &["a", "locked"], &[1]).await;
        let id = task["id"].as_str().unwrap_or_default().to_string();
        let r = client
            .patch(
                &format!("/api/tasks/{id}"),
                json!({ "title": "New", "checklist": [{ "label": "x" }], "residents": [2] }),
            )
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(codes(&r.body), json!({ "checklist": ["checklist.locked"] }), "[{}] {}", t.name, r.text);
        assert_eq!(stored_labels(&client).await, ["a", "locked"], "[{}] nothing changed", t.name);
        let title = client.get("/api/task_items/all").await;
        assert_eq!(title.status, 200, "[{}]", t.name);
        assert_eq!(t.count("task_residents").await, 1, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn append_adds_to_the_stored_rows() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t, Nested::replace, false).test_client();
        let task = create(&client, &[], &[1]).await;
        let id = task["id"].as_str().unwrap_or_default().to_string();
        let r = client
            .put(&format!("/api/tasks/{id}"), json!({ "title": "T", "per_person": true, "residents": [2] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(t.count("task_residents").await, 2, "[{}] update().nested(..append)", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn sync_updates_adds_and_removes_by_key() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t, Nested::sync, false).test_client();
        let task = create(&client, &["a", "b", "c"], &[]).await;
        let id = task["id"].as_str().unwrap_or_default().to_string();
        let old = task["checklist"].as_array().cloned().unwrap_or_default();
        let (a, c) = (old[0]["id"].clone(), old[2]["id"].clone());

        // c first and renamed, a kept, b left out, one new row.
        let r = client
            .patch(
                &format!("/api/tasks/{id}"),
                json!({ "checklist": [{ "id": c, "label": "c2" }, { "id": a, "label": "a" }, { "label": "new" }] }),
            )
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let list = r.body["checklist"].as_array().cloned().unwrap_or_default();
        assert_eq!(labels(&r.body["checklist"]), ["c2", "a", "new"], "[{}] {}", t.name, r.text);
        assert_eq!((list[0]["id"].clone(), list[1]["id"].clone()), (c.clone(), a.clone()), "[{}] keys kept", t.name);
        assert!(is_uuid(&list[2]["id"]) && list[2]["id"] != a && list[2]["id"] != c, "[{}] a new key", t.name);
        let orders: Vec<&Value> = list.iter().map(|r| &r["sort_order"]).collect();
        assert_eq!(orders, [&json!(0), &json!(1), &json!(2)], "[{}] positions follow the list", t.name);
        assert_eq!(stored_labels(&client).await, ["a", "c2", "new"], "[{}] b was removed", t.name);
        assert_eq!(r.body["removed"], 1, "[{}]", t.name);

        // A key of another task's row: 400 on that key, nothing changes.
        let other = create(&client, &["z"], &[]).await;
        let foreign = other["checklist"][0]["id"].clone();
        let r = client
            .patch(&format!("/api/tasks/{id}"), json!({ "checklist": [{ "id": foreign, "label": "stolen" }] }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(codes(&r.body), json!({ "checklist.0.id": ["reference"] }), "[{}] {}", t.name, r.text);
        assert_eq!(stored_labels(&client).await, ["a", "c2", "new", "z"], "[{}]", t.name);

        // On insert the key is still not the client's.
        let r = client
            .post("/api/tasks", json!({ "title": "T", "per_person": false, "checklist": [{ "id": a, "label": "x" }] }))
            .await;
        assert_eq!(codes(&r.body), json!({ "checklist.0.id": ["not_allowed"] }), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn recorded_steps_equal_explain_on_patch() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let app = app(&t, Nested::sync, true);
        let client = app.test_client();
        let task = create(&client, &["a", "b"], &[1]).await;
        let id = task["id"].as_str().unwrap_or_default().to_string();
        let a = task["checklist"][0]["id"].clone();
        let r = client
            .patch(
                &format!("/api/tasks/{id}"),
                json!({ "checklist": [{ "id": a, "label": "a2" }, { "label": "n1" }, { "label": "n2" }], "residents": [1, 2] }),
            )
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let route = app.routes().into_iter().find(|r| r.method == "PATCH" && r.path == "/api/tasks/{id}");
        let described = route.as_ref().map(|r| r.step_labels()).unwrap_or_default();
        assert_eq!(r.steps(), described, "[{}]", t.name);
        let explain = route.map(|r| r.explain()).unwrap_or_default();
        assert!(explain.contains("on update: sync") && explain.contains("before_remove"), "[{}] {explain}", t.name);
        t
    })
    .await;
}

// ---- policies -----------------------------------------------------------------------------

async fn allow(_ctx: PolicyCtx<AppState, ()>) -> PolicyResult {
    Ok(())
}

async fn no_removing_done(ctx: PolicyCtx<AppState, ()>) -> PolicyResult {
    match ctx
        .item
        .as_ref()
        .and_then(|r| r.opt_str(items::LABEL).ok().flatten())
    {
        Some("done") => Err(Deny::because("item.done").into()),
        _ => Ok(()),
    }
}

#[tokio::test]
async fn removed_rows_run_the_related_tables_delete_policy() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let mut api = Api::new(AppConfig::default(), t.db.clone(), AppState { org: "acme".into() });
        api.prefix("/api");
        api.policy(
            Policy::<AppState, ()>::new(&items::TABLE)
                .create(allow)
                .delete(no_removing_done),
        );
        let r = api.resource("tasks", &tasks::TABLE);
        r.insert()
            .fillable([tasks::TITLE, tasks::PER_PERSON])
            .key(Key::uuid_v7())
            .before_insert(org)
            .nested(checklist(Nested::replace));
        r.patch()
            .fillable([tasks::TITLE])
            .nested(checklist(Nested::replace));
        api.resource("task_items", &items::TABLE).list_all();
        let client = api.build().expect("build").test_client();
        let task = create(&client, &["done", "open"], &[]).await;
        let id = task["id"].as_str().unwrap_or_default().to_string();
        let r = client
            .patch(&format!("/api/tasks/{id}"), json!({ "checklist": [{ "label": "x" }] }))
            .await;
        assert_eq!(r.status, 403, "[{}] {}", t.name, r.text);
        assert_eq!(stored_labels(&client).await, ["done", "open"], "[{}] rolled back", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_checks() {
    // E119: no mode on patch. E120: sync on a through. E109 (twice): sync needs the related
    // table's update and delete rules.
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), AppState { org: String::new() });
    api.policy(Policy::<AppState, ()>::new(&items::TABLE).create(allow));
    let r = api.resource("tasks", &tasks::TABLE);
    r.patch().fillable([tasks::TITLE]).nested(checklist(|n| n));
    r.update()
        .fillable([tasks::TITLE])
        .nested(checklist(Nested::sync))
        .nested(residents_nested(Nested::sync));
    let errors = api.build().err().expect("fails");
    let mut found = errors.codes();
    found.sort();
    assert_eq!(found, ["KERVAN-E109", "KERVAN-E109", "KERVAN-E119", "KERVAN-E120"], "{errors}");
}

#[tokio::test]
async fn put_nested_writes_one_relation_on_its_own_route() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let mut api = Api::new(AppConfig::default(), t.db.clone(), AppState { org: "acme".into() });
        api.prefix("/api");
        let r = api.resource("tasks", &tasks::TABLE);
        r.insert()
            .fillable([tasks::TITLE, tasks::PER_PERSON])
            .key(Key::uuid_v7())
            .before_insert(org)
            .nested(checklist(Nested::replace))
            .nested(residents_nested(Nested::replace));
        r.update().fillable([tasks::TITLE, tasks::PER_PERSON]);
        r.put_nested(residents_nested(Nested::replace));
        r.put_nested(checklist(Nested::sync)).after_update(report);
        api.resource("task_items", &items::TABLE).list_all();
        let app = api.build().expect("build");
        let client = app.test_client();
        let task = create(&client, &["a"], &[1]).await;
        let id = task["id"].as_str().unwrap_or_default().to_string();

        let r = client
            .put(&format!("/api/tasks/{id}/residents"), json!({ "residents": [2] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["id"], json!(id), "[{}] the parent row", t.name);
        assert_eq!(r.body["residents"][0]["name"], "Mehmet", "[{}] {}", t.name, r.text);
        assert_eq!(t.count("task_residents").await, 1, "[{}]", t.name);

        let r = client
            .put(&format!("/api/tasks/{id}/checklist"), json!({ "checklist": [{ "label": "b" }] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(
            (r.body["written"].clone(), r.body["removed"].clone()),
            (json!(1), json!(1)),
            "[{}] hooks run",
            t.name
        );
        assert_eq!(stored_labels(&client).await, ["b"], "[{}]", t.name);

        // Other body keys are not columns here.
        let r = client
            .put(&format!("/api/tasks/{id}/residents"), json!({ "title": "x", "residents": [] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["title"], "T", "[{}] the title is not fillable on this route", t.name);
        let r = client
            .put("/api/tasks/00000000-0000-7000-8000-000000000000/residents", json!({ "residents": [1] }))
            .await;
        assert_eq!(r.status, 404, "[{}] {}", t.name, r.text);

        let doc = app.openapi();
        let paths = doc["paths"].as_object().cloned().unwrap_or_default();
        assert!(paths.contains_key("/api/tasks/{id}/residents") && paths.contains_key("/api/tasks/{id}"), "{paths:?}");
        let mut ids: Vec<String> = paths
            .values()
            .flat_map(|p| p.as_object().cloned().unwrap_or_default().into_values())
            .filter_map(|op| op["operationId"].as_str().map(str::to_string))
            .collect();
        let count = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), count, "operation ids are unique: {ids:?}");
        t
    })
    .await;
}

#[tokio::test]
async fn put_nested_has_its_own_openapi_body() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), AppState { org: String::new() });
    api.prefix("/api");
    let r = api.resource("tasks", &tasks::TABLE);
    r.update().fillable([tasks::TITLE]);
    r.put_nested(residents_nested(Nested::replace));
    let app = api.build().expect("build");
    let doc = app.openapi();
    let body =
        |path: &str| doc["paths"][path]["put"]["requestBody"]["content"]["application/json"]["schema"]["$ref"].clone();
    let (update, nested) = (body("/api/tasks/{id}"), body("/api/tasks/{id}/residents"));
    assert_ne!(update, nested, "two components");
    let name = |r: &Value| {
        r.as_str()
            .and_then(|s| s.rsplit('/').next())
            .unwrap_or_default()
            .to_string()
    };
    let schema = |r: &Value| doc["components"]["schemas"][name(r)].to_string();
    assert!(schema(&update).contains("title") && !schema(&update).contains("residents"), "{}", schema(&update));
    assert!(schema(&nested).contains("residents") && !schema(&nested).contains("title"), "{}", schema(&nested));
}
