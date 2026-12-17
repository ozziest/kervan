//! `insert().nested(..)` with server values and hooks: `.key(..)`, `.position(..)`,
//! `.before_each(..)`, `.before_write(..)`, `.after_write(..)`, `.pivot(..)`, and the parent's
//! `before_insert` reading and changing the nested input. Tables shaped like a real multi-tenant
//! app: uuid keys the database does not make, an `org` column the client never sends, a
//! `sort_order`, and a pivot table with its own key. On every backend.

use crate::common::{TestDb, codes, each_backend};
use kervan::prelude::*;
use kervan::rules::required;
use kervan::schema::Relation;
use kervan::testing::TestClient;
use kervan::{AfterInsert, BeforeInsert, NestedInput, NestedRow, NestedRows};
use serde_json::{Value, json};

pub mod tasks {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("tasks", ID, &[ID, ORG, TITLE, PER_PERSON]);
    pub const ID: Column = Column::new("tasks", "id", ColumnType::Uuid);
    pub const ORG: Column = Column::new("tasks", "org", ColumnType::Text);
    pub const TITLE: Column = Column::new("tasks", "title", ColumnType::Text);
    pub const PER_PERSON: Column = Column::new("tasks", "per_person", ColumnType::Boolean);
}

pub mod items {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("task_items", ID, &[ID, ORG, TASK_ID, SORT_ORDER, LABEL]);
    pub const ID: Column = Column::new("task_items", "id", ColumnType::Uuid);
    pub const ORG: Column = Column::new("task_items", "org", ColumnType::Text);
    pub const TASK_ID: Column = Column::new("task_items", "task_id", ColumnType::Uuid);
    pub const SORT_ORDER: Column = Column::new("task_items", "sort_order", ColumnType::Integer);
    pub const LABEL: Column = Column::new("task_items", "label", ColumnType::Text);
}

pub mod people {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("people", ID, &[ID, NAME]);
    pub const ID: Column = Column::new("people", "id", ColumnType::BigInt);
    pub const NAME: Column = Column::new("people", "name", ColumnType::Text);
}

pub mod residents {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("task_residents", ID, &[ID, ORG, TASK_ID, PERSON_ID]);
    pub const ID: Column = Column::new("task_residents", "id", ColumnType::Uuid);
    pub const ORG: Column = Column::new("task_residents", "org", ColumnType::Text);
    pub const TASK_ID: Column = Column::new("task_residents", "task_id", ColumnType::Uuid);
    pub const PERSON_ID: Column = Column::new("task_residents", "person_id", ColumnType::BigInt);
}

pub(crate) const ITEMS: Relation = Relation::has_many("checklist", tasks::ID, items::TASK_ID);
pub(crate) const RESIDENTS: Relation =
    Relation::through("residents", tasks::ID, residents::TASK_ID, residents::PERSON_ID, people::ID);

pub(crate) fn ddl(backend: &str) -> String {
    let (uuid, id) = match backend {
        "postgres" => ("UUID", "BIGSERIAL PRIMARY KEY"),
        "mysql" => ("CHAR(36)", "BIGINT AUTO_INCREMENT PRIMARY KEY"),
        _ => ("TEXT", "INTEGER PRIMARY KEY AUTOINCREMENT"),
    };
    let big = if backend == "sqlite" { "INTEGER" } else { "BIGINT" };
    let text = if backend == "mysql" { "VARCHAR(100)" } else { "TEXT" };
    format!(
        "CREATE TABLE tasks (id {uuid} PRIMARY KEY, org {text} NOT NULL, title TEXT NOT NULL, per_person BOOLEAN NOT NULL);
         CREATE TABLE task_items (
             id {uuid} PRIMARY KEY, org {text} NOT NULL, task_id {uuid} NOT NULL REFERENCES tasks (id),
             sort_order INTEGER NOT NULL, label TEXT NOT NULL
         );
         CREATE TABLE people (id {id}, name TEXT NOT NULL);
         CREATE TABLE task_residents (
             id {uuid} PRIMARY KEY, org {text} NOT NULL, task_id {uuid} NOT NULL REFERENCES tasks (id),
             person_id {big} NOT NULL REFERENCES people (id)
         )"
    )
}

/// The app state: the tenant every row of this test belongs to.
pub(crate) struct AppState {
    pub(crate) org: String,
}

// ---- the hooks, as an app writes them ------------------------------------------------------

/// Every checklist item belongs to the caller's org.
pub(crate) async fn stamp_item(mut ctx: NestedRow<AppState>) -> HookResult<NestedRow<AppState>> {
    ctx.row.set(items::ORG, ctx.state.org.clone());
    if ctx.row.opt_str(items::LABEL)? == Some("forbidden") {
        return Err(ctx.field_error(items::LABEL, "label.forbidden", "This label is not allowed."));
    }
    Ok(ctx)
}

/// Every resident link belongs to the caller's org.
pub(crate) async fn stamp_resident(mut ctx: NestedRow<AppState>) -> HookResult<NestedRow<AppState>> {
    ctx.row.set(residents::ORG, ctx.state.org.clone());
    Ok(ctx)
}

/// Sees all items with their generated keys: numbers the labels and points at the first item.
async fn number_items(mut ctx: NestedRows<AppState>) -> HookResult<NestedRows<AppState>> {
    let first = ctx.rows.first().and_then(|r| r.get(items::ID)).cloned();
    assert!(first.is_some(), "keys are generated before before_write");
    let total = ctx.rows.len();
    for row in &mut ctx.rows {
        let label = format!("{} of {total}", row.require_str(items::LABEL)?);
        row.set(items::LABEL, label);
    }
    Ok(ctx)
}

/// Fails on purpose, after the items are written, to prove the rollback.
async fn refuse_boom(ctx: NestedRows<AppState>) -> HookResult<NestedRows<AppState>> {
    if ctx
        .rows
        .iter()
        .any(|r| r.opt_str(items::LABEL).ok().flatten() == Some("boom of 1"))
    {
        return Err(ApiError::bad_request("boom", "Boom.").into());
    }
    Ok(ctx)
}

/// The parent sees the nested input: a per-person task needs residents, and an empty checklist
/// gets a default item.
async fn prepare_task(mut ctx: BeforeInsert<AppState>) -> HookResult<BeforeInsert<AppState>> {
    ctx.form.set(tasks::ORG, ctx.state.org.clone());
    if ctx.form.opt_bool(tasks::PER_PERSON)? == Some(true) && ctx.nested_keys("residents").is_empty() {
        return Err(ApiError::bad_request("task.residents_required", "A per-person task lists its residents.").into());
    }
    if let Some(rows) = ctx.nested_rows_mut("checklist")
        && rows.is_empty()
    {
        rows.push(Record::new().with(items::LABEL, "default"));
    }
    Ok(ctx)
}

async fn count_written(mut ctx: AfterInsert<AppState>) -> HookResult<AfterInsert<AppState>> {
    let n = ctx.nested("checklist").len();
    ctx.item.set_extra("items_written", n);
    Ok(ctx)
}

fn checklist() -> Nested<AppState> {
    Nested::has_many(ITEMS, View::raw(&items::TABLE))
        .create([items::LABEL])
        .validation(Rules::new().field(items::LABEL, [required()]))
        .key(Key::uuid_v7())
        .position(items::SORT_ORDER)
        .before_each(stamp_item)
        .before_write(number_items)
        .after_write(refuse_boom)
        .max_items(10)
}

fn residents_nested() -> Nested<AppState> {
    Nested::through(RESIDENTS, View::raw(&people::TABLE))
        .link()
        .pivot(&residents::TABLE)
        .key(Key::uuid_v7())
        .before_each(stamp_resident)
        .max_items(10)
}

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), AppState { org: "acme".into() });
    api.prefix("/api");
    api.resource("tasks", &tasks::TABLE)
        .insert()
        .fillable([tasks::TITLE, tasks::PER_PERSON])
        .key(Key::uuid_v7())
        .nested(checklist())
        .nested(residents_nested())
        .before_insert(prepare_task)
        .after_insert(count_written);
    api.resource("task_residents", &residents::TABLE).list_all();
    api.resource("task_items", &items::TABLE).list_all();
    api.build().expect("build").test_client()
}

pub(crate) fn is_uuid(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
}

pub(crate) async fn seed(t: &TestDb) {
    t.exec("INSERT INTO people (id, name) VALUES (1, 'Ayse'), (2, 'Mehmet')")
        .await;
}

#[tokio::test]
async fn server_values_and_hooks_fill_every_row() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t);
        let r = client
            .post(
                "/api/tasks",
                json!({
                    "title": "Morning round",
                    "per_person": true,
                    "checklist": [{ "label": "wash" }, { "label": "dress" }],
                    "residents": [2, 1, 2],
                }),
            )
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let task_id = r.body["id"].clone();
        assert!(is_uuid(&task_id), "[{}] insert().key(..) made the task key: {task_id}", t.name);
        assert_eq!(r.body["org"], "acme", "[{}] before_insert set the org", t.name);
        assert_eq!(r.body["items_written"], 2, "[{}] after_insert sees the written rows", t.name);

        let list = r.body["checklist"].as_array().cloned().unwrap_or_default();
        assert_eq!(list.len(), 2, "[{}] {}", t.name, r.text);
        for (i, item) in list.iter().enumerate() {
            assert!(is_uuid(&item["id"]), "[{}] .key(..) on each item", t.name);
            assert_eq!(item["sort_order"], i, "[{}] .position(..)", t.name);
            assert_eq!(item["org"], "acme", "[{}] before_each", t.name);
            assert_eq!(item["task_id"], task_id, "[{}] the parent link", t.name);
        }
        assert_eq!(list[0]["label"], "wash of 2", "[{}] before_write saw every row", t.name);
        assert_eq!(list[1]["label"], "dress of 2", "[{}]", t.name);

        // The pivot rows: their own key and org, one per distinct person.
        let links = client.get("/api/task_residents/all").await;
        assert_eq!(links.status, 200, "[{}] {}", t.name, links.text);
        let links = links.body.as_array().cloned().unwrap_or_default();
        assert_eq!(links.len(), 2, "[{}] duplicates count once", t.name);
        for link in &links {
            assert!(is_uuid(&link["id"]), "[{}] .key(..) on each pivot row", t.name);
            assert_eq!(link["org"], "acme", "[{}] before_each on pivot rows", t.name);
            assert_eq!(link["task_id"], task_id, "[{}]", t.name);
        }
        let names: Vec<&str> = r.body["residents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["name"].as_str())
            .collect();
        assert_eq!(names, ["Mehmet", "Ayse"], "[{}] the response has the linked rows", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn the_client_cannot_send_server_values() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post(
                "/api/tasks",
                json!({
                    "title": "T", "per_person": false,
                    "checklist": [{ "label": "a", "sort_order": 9, "org": "evil", "id": "x" }],
                }),
            )
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(
            codes(&r.body),
            json!({
                "checklist.0.id": ["not_allowed"],
                "checklist.0.org": ["not_allowed"],
                "checklist.0.sort_order": ["not_allowed"],
            }),
            "[{}] {}",
            t.name,
            r.text
        );
        assert_eq!(t.count("tasks").await, 0);
        // The parent key is not fillable either: a sent `id` is ignored, the generated one is used.
        let r = client
            .post("/api/tasks", json!({ "title": "T", "per_person": false, "id": "x" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert!(is_uuid(&r.body["id"]), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn a_hook_error_rolls_back_everything() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t);

        // before_each: a field error under the row's full path.
        let r = client
            .post(
                "/api/tasks",
                json!({ "title": "T", "per_person": false, "checklist": [{ "label": "ok" }, { "label": "forbidden" }] }),
            )
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(codes(&r.body), json!({ "checklist.1.label": ["label.forbidden"] }), "[{}] {}", t.name, r.text);

        // after_write: the items were written, then the hook refused.
        let r = client
            .post(
                "/api/tasks",
                json!({ "title": "T", "per_person": false, "checklist": [{ "label": "boom" }], "residents": [1] }),
            )
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "boom", "[{}] {}", t.name, r.text);

        assert_eq!(
            (t.count("tasks").await, t.count("task_items").await, t.count("task_residents").await),
            (0, 0, 0),
            "[{}] nothing stays",
            t.name
        );
        t
    })
    .await;
}

#[tokio::test]
async fn before_insert_reads_and_changes_the_nested_input() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t);

        // Reads the keys: a per-person task without residents is refused.
        let r = client
            .post("/api/tasks", json!({ "title": "T", "per_person": true, "residents": [] }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "task.residents_required", "[{}] {}", t.name, r.text);

        // Changes the rows: an empty checklist gets a default item, which still goes through
        // .key, .position, before_each and before_write.
        let r = client
            .post("/api/tasks", json!({ "title": "T", "per_person": false, "checklist": [] }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let item = &r.body["checklist"][0];
        assert_eq!(item["label"], "default of 1", "[{}] {}", t.name, r.text);
        assert_eq!((item["org"].clone(), item["sort_order"].clone()), (json!("acme"), json!(0)), "[{}]", t.name);
        assert!(is_uuid(&item["id"]), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn hooks_unit_test_without_http() {
    let endpoint = kervan::EndpointInfo::test(&tasks::TABLE, kervan::EndpointKind::Insert);
    let state = || AppState { org: "acme".into() };
    let ctx = NestedRow::test(state(), endpoint, "checklist", 0, Record::new(), Record::new().with(items::LABEL, "a"));
    let Ok(ctx) = stamp_item(ctx).await else { panic!("stamp_item refused") };
    assert_eq!(ctx.row.opt_str(items::ORG).ok().flatten(), Some("acme"));

    let ctx = BeforeInsert::test(state(), endpoint, Record::new().with(tasks::PER_PERSON, true));
    assert!(prepare_task(ctx).await.is_err(), "no residents");
    let ctx = BeforeInsert::test(state(), endpoint, Record::new().with(tasks::PER_PERSON, true))
        .with_nested_keys("residents", vec![json!(1)]);
    assert!(prepare_task(ctx).await.is_ok());
}

async fn noop_row(ctx: NestedRow<()>) -> HookResult<NestedRow<()>> {
    Ok(ctx)
}

#[tokio::test]
async fn build_checks() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.resource("tasks", &tasks::TABLE)
        .insert()
        // E118: the generated key is also fillable.
        .fillable([tasks::ID, tasks::TITLE])
        .key(Key::uuid_v7())
        // E117: the key and the position are in .create([..]).
        .nested(
            Nested::has_many(ITEMS, View::raw(&items::TABLE))
                .create([items::LABEL, items::ID, items::SORT_ORDER])
                .key(Key::uuid_v7())
                .position(items::SORT_ORDER)
                .max_items(5),
        )
        // E117: a pivot hook without .pivot(..).
        .nested(
            Nested::through(RESIDENTS, View::raw(&people::TABLE))
                .link()
                .before_each(noop_row)
                .max_items(5),
        );
    api.resource("people", &people::TABLE)
        .insert()
        .fillable([people::NAME])
        // E118: a bigint key cannot be a uuid.
        .key(Key::uuid_v7());
    let errors = api.build().err().expect("fails");
    let mut found = errors.codes();
    found.sort();
    assert_eq!(found, ["KERVAN-E117", "KERVAN-E117", "KERVAN-E117", "KERVAN-E118", "KERVAN-E118"], "{errors}");

    // E117: .pivot(..) of another table, .position(..) on a has_one.
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.resource("tasks", &tasks::TABLE)
        .insert()
        .fillable([tasks::TITLE])
        .nested(
            Nested::through(RESIDENTS, View::raw(&people::TABLE))
                .link()
                .pivot(&items::TABLE)
                .max_items(5),
        );
    let errors = api.build().err().expect("fails");
    assert_eq!(errors.codes(), ["KERVAN-E117"], "{errors}");
}

// ---- .input(hook) and .body_key(..): the app's own body shape -----------------------------

/// `"steps": ["wash", "dress"]`: plain labels instead of objects.
async fn steps_input(mut ctx: NestedInput<AppState, Vec<String>>) -> HookResult<NestedInput<AppState, Vec<String>>> {
    let rows = ctx
        .body
        .iter()
        .map(|label| Record::new().with(items::LABEL, label.as_str()))
        .collect();
    ctx.create(rows);
    Ok(ctx)
}

/// `"who": {"person_ids": [1, 2], "per_person": true}`: the keys to link, plus a parent column.
#[derive(serde::Deserialize, schemars::JsonSchema)]
struct WhoIn {
    person_ids: Vec<i64>,
    #[serde(default)]
    per_person: bool,
}

async fn who_input(mut ctx: NestedInput<AppState, WhoIn>) -> HookResult<NestedInput<AppState, WhoIn>> {
    ctx.parent.set(tasks::PER_PERSON, ctx.body.per_person);
    let keys = ctx.body.person_ids.clone();
    ctx.link(keys);
    Ok(ctx)
}

async fn stamp_org(mut ctx: BeforeInsert<AppState>) -> HookResult<BeforeInsert<AppState>> {
    ctx.form.set(tasks::ORG, ctx.state.org.clone());
    Ok(ctx)
}

fn input_app(t: &TestDb, steps_header: bool) -> kervan::app::BuiltApp<AppState> {
    let config = AppConfig { steps_header, ..AppConfig::default() };
    let mut api = Api::new(config, t.db.clone(), AppState { org: "acme".into() });
    api.prefix("/api");
    api.resource("tasks", &tasks::TABLE)
        .insert()
        .fillable([tasks::TITLE])
        .key(Key::uuid_v7())
        .before_insert(stamp_org)
        .nested(
            Nested::has_many(ITEMS, View::raw(&items::TABLE))
                .body_key("steps")
                .input(steps_input)
                .validation(Rules::new().field(items::LABEL, [required()]))
                .key(Key::uuid_v7())
                .position(items::SORT_ORDER)
                .before_each(stamp_item)
                .max_items(3),
        )
        .nested(
            Nested::through(RESIDENTS, View::raw(&people::TABLE))
                .link()
                .body_key("who")
                .input(who_input)
                .pivot(&residents::TABLE)
                .key(Key::uuid_v7())
                .before_each(stamp_resident)
                .max_items(5),
        );
    api.build().expect("build")
}

#[tokio::test]
async fn input_turns_the_app_shape_into_rows_and_keys() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = input_app(&t, false).test_client();
        let r = client
            .post(
                "/api/tasks",
                json!({ "title": "T", "steps": ["wash", "dress"], "who": { "person_ids": [1, 2, 1], "per_person": true } }),
            )
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["per_person"], true, "[{}] the input hook set a parent column", t.name);
        let steps = r.body["checklist"].as_array().cloned().unwrap_or_default();
        let labels: Vec<&str> = steps.iter().filter_map(|s| s["label"].as_str()).collect();
        assert_eq!(labels, ["wash", "dress"], "[{}] response key is the relation's name", t.name);
        assert_eq!((steps[1]["sort_order"].clone(), steps[1]["org"].clone()), (json!(1), json!("acme")), "[{}]", t.name);
        assert_eq!(r.body["residents"].as_array().map(Vec::len), Some(2), "[{}] {}", t.name, r.text);
        assert_eq!(t.count("task_residents").await, 2, "[{}]", t.name);

        // A body that does not fit the type: 400 on the body key, nothing written.
        let r = client.post("/api/tasks", json!({ "title": "T", "who": { "person_ids": "x" } })).await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(codes(&r.body), json!({ "who": ["input"] }), "[{}] {}", t.name, r.text);

        // What the hook gives still goes through every check: limits, rules, the link check.
        let r = client.post("/api/tasks", json!({ "title": "T", "steps": ["a", "b", "c", "d"] })).await;
        assert_eq!(codes(&r.body), json!({ "steps": ["max.items"] }), "[{}] {}", t.name, r.text);
        let r = client.post("/api/tasks", json!({ "title": "T", "who": { "person_ids": [99] } })).await;
        assert_eq!(codes(&r.body), json!({ "who": ["reference"] }), "[{}] {}", t.name, r.text);
        let r = client.post("/api/tasks", json!({ "title": "T", "steps": [""] })).await;
        assert_eq!(codes(&r.body), json!({ "steps.0.label": ["required"] }), "[{}] {}", t.name, r.text);

        // The relation's name is not a body key any more.
        let r = client.post("/api/tasks", json!({ "title": "T", "checklist": [{ "label": "x" }], "who": { "person_ids": [] } })).await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert!(r.body.get("checklist").is_none(), "[{}] {}", t.name, r.text);
        assert_eq!(t.count("tasks").await, 2, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn recorded_steps_equal_explain() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let app = input_app(&t, true);
        let client = app.test_client();
        let r = client
            .post("/api/tasks", json!({ "title": "T", "steps": ["a", "b", "c"], "who": { "person_ids": [1, 2] } }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let route = app
            .routes()
            .into_iter()
            .find(|r| r.method == "POST" && r.path == "/api/tasks");
        let described = route.as_ref().map(|r| r.step_labels()).unwrap_or_default();
        assert_eq!(r.steps(), described, "[{}]", t.name);
        let explain = route.map(|r| r.explain()).unwrap_or_default();
        for needed in [
            "form.key",
            "nested.checklist.input",
            "nested.residents.input",
            "before_each",
            "key uuid v7",
            "position sort_order",
        ] {
            assert!(explain.contains(needed), "[{}] {needed} in:\n{explain}", t.name);
        }
        t
    })
    .await;
}

#[tokio::test]
async fn openapi_documents_the_input_type() {
    let t = crate::common::sqlite().await;
    let app = input_app(&t, false);
    let doc = app.openapi();
    let body = &doc["components"]["schemas"]["tasks.insert.body"];
    let text = body.to_string();
    assert!(text.contains("person_ids") && text.contains("\"steps\""), "{body:#}");
    assert!(!text.contains("$ref\":\"#/$defs"), "inlined: {body:#}");
}

#[tokio::test]
async fn input_hook_unit_test_without_http() {
    let endpoint = kervan::EndpointInfo::test(&tasks::TABLE, kervan::EndpointKind::Insert);
    let body = WhoIn { person_ids: vec![1, 2], per_person: true };
    let ctx = NestedInput::test(AppState { org: "acme".into() }, endpoint, "who", body, Record::new());
    let Ok(ctx) = who_input(ctx).await else { panic!("who_input refused") };
    assert_eq!(ctx.linked(), [json!(1), json!(2)]);
    assert_eq!(ctx.parent.opt_bool(tasks::PER_PERSON).ok().flatten(), Some(true));
}
