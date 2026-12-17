//! Hooks, events, commit events and transactions, on both backends.

use std::sync::{Arc, Mutex};

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend, eventually, settle};
use kervan::prelude::*;
use kervan::testing::TestClient;
use kervan::{AfterInsert, BeforeInsert, ItemQuery, PageResult, ShowQuery};
use serde_json::json;

/// Test state. Fields are `Arc`s so the test keeps a clone that sees what the app writes.
#[derive(Clone, Default)]
struct State {
    log: Arc<Mutex<Vec<String>>>,
    leaked: Arc<Mutex<Option<Db>>>,
}

impl State {
    fn push(&self, entry: impl Into<String>) {
        if let Ok(mut log) = self.log.lock() {
            log.push(entry.into());
        }
    }
    fn entries(&self) -> Vec<String> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }
    fn has(&self, entry: &str) -> bool {
        self.entries().iter().any(|e| e == entry)
    }
}

type Ins = BeforeInsert<State>;
type AftIns = AfterInsert<State>;

fn client(t: &TestDb, resource: impl FnOnce(&mut Api<State>)) -> (TestClient, State) {
    let state = State::default();
    let app = {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), state.clone());
        api.prefix("/api");
        (resource)(&mut api);
        api.build().expect("build")
    };
    (app.test_client(), state)
}

fn new_user() -> Value {
    json!({ "email": "ada@example.com", "name": "ada" })
}

fn users_insert(endpoint: &mut kervan::Insert<State>) {
    endpoint.fillable([users::EMAIL, users::NAME]);
}

// ---- hooks used below (named functions, the canonical form) --------------------------------

async fn log_first(ctx: Ins) -> HookResult<Ins> {
    ctx.state.push("hook 1");
    Ok(ctx)
}

async fn capitalize_name(mut ctx: Ins) -> HookResult<Ins> {
    let name = ctx.form.require_str(users::NAME)?.to_uppercase();
    ctx.form.set(users::NAME, name);
    ctx.state.push("hook 2");
    Ok(ctx)
}

async fn event_before(ctx: Ins) -> TaskResult {
    ctx.state
        .push(format!("event before (tx: {})", ctx.db.is_transaction()));
    Ok(())
}

async fn event_after(ctx: AftIns) -> TaskResult {
    ctx.state.push("event after");
    Ok(())
}

async fn commit_event(ctx: AftIns) -> TaskResult {
    ctx.state
        .push(format!("commit {}", ctx.item.require_str(users::NAME)?));
    Ok(())
}

async fn second_commit_event(ctx: AftIns) -> TaskResult {
    ctx.state.push("commit 2");
    Ok(())
}

async fn reject(ctx: AftIns) -> HookResult<AftIns> {
    ctx.state
        .push(format!("reject (tx: {})", ctx.db.is_transaction()));
    Err(ApiError::bad_request("test.rejected", "Rejected by hook.").into())
}

async fn respond_early(_ctx: AftIns) -> HookResult<AftIns> {
    Err(Halt::respond(Response::ok(json!({ "custom": true }))))
}

async fn explode(_ctx: AftIns) -> HookResult<AftIns> {
    panic!("boom");
}

async fn leak_db(ctx: AftIns) -> HookResult<AftIns> {
    if let Ok(mut slot) = ctx.state.leaked.lock() {
        *slot = Some(ctx.db.clone());
    }
    Ok(ctx)
}

async fn only_ada(mut ctx: ShowQuery<State>) -> HookResult<ShowQuery<State>> {
    ctx.query.where_eq(users::NAME, "ada")?;
    Ok(ctx)
}

async fn wrong_type_filter(mut ctx: ItemQuery<State>) -> HookResult<ItemQuery<State>> {
    ctx.query.where_eq(users::AGE, "not a number")?;
    Ok(ctx)
}

async fn add_non_column(mut ctx: Ins) -> HookResult<Ins> {
    ctx.form.set_extra("is_admin", true);
    Ok(ctx)
}

async fn count_page(ctx: PageResult<State>) -> TaskResult {
    ctx.state
        .push(format!("page total {}", ctx.result.total.unwrap_or_default()));
    Ok(())
}

// ---- tests -----------------------------------------------------------------------------------

#[tokio::test]
async fn hooks_run_in_order_and_events_start() {
    each_backend(ddl, |t| async move {
        let (client, state) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .insert()
                .with(users_insert)
                .transaction()
                .before_insert(log_first)
                .before_insert_event(event_before)
                .before_insert(capitalize_name)
                .after_insert_event(event_after)
                .after_commit_event(commit_event)
                .after_commit_event(second_commit_event);
        });
        let r = client.post("/api/users", new_user()).await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["name"], "ADA", "the hook changed the form before the INSERT");

        let log = state.entries();
        let first = log.iter().position(|e| e == "hook 1");
        let second = log.iter().position(|e| e == "hook 2");
        assert!(first < second && first.is_some(), "{log:?}");

        eventually("events", || state.has("event before (tx: false)") && state.has("event after")).await;
        eventually("commit events", || state.has("commit ADA") && state.has("commit 2")).await;
        t
    })
    .await;
}

#[tokio::test]
async fn rollback_keeps_events_but_skips_commit_events() {
    each_backend(ddl, |t| async move {
        let (client, state) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .insert()
                .with(users_insert)
                .transaction()
                .after_insert_event(event_after)
                .after_insert(reject)
                .after_insert_event(second_commit_event)
                .after_commit_event(commit_event);
        });
        let r = client.post("/api/users", new_user()).await;
        assert_eq!((r.status, r.body["code"].as_str()), (400, Some("test.rejected")));
        assert_eq!(t.count("users").await, 0, "[{}] rolled back", t.name);
        assert!(state.has("reject (tx: true)"), "hooks see the transaction");

        eventually("event attached before the failing hook", || state.has("event after")).await;
        settle().await;
        assert!(!state.has("commit 2"), "an event after a failing hook does not start");
        assert!(!state.has("commit ada"), "commit events never run for a failed request");
        t
    })
    .await;
}

#[tokio::test]
async fn without_transaction_each_write_is_final() {
    each_backend(ddl, |t| async move {
        let (client, _) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.insert().with(users_insert).after_insert(reject);
        });
        assert_eq!(client.post("/api/users", new_user()).await.status, 400);
        assert_eq!(t.count("users").await, 1, "[{}] no transaction: the INSERT stays", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn halt_respond_2xx_commits() {
    each_backend(ddl, |t| async move {
        let (client, state) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .insert()
                .with(users_insert)
                .transaction()
                .after_insert(respond_early)
                .after_commit_event(commit_event);
        });
        let r = client.post("/api/users", new_user()).await;
        assert_eq!((r.status, &r.body), (200, &json!({ "custom": true })));
        assert_eq!(t.count("users").await, 1, "[{}] 2xx short-circuit commits", t.name);
        settle().await;
        assert!(state.entries().is_empty(), "a short-circuit has no final context, so no commit events");
        t
    })
    .await;
}

#[tokio::test]
async fn panic_becomes_500_and_rolls_back() {
    each_backend(ddl, |t| async move {
        let (client, _) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .insert()
                .with(users_insert)
                .transaction()
                .after_insert(explode);
            resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        });
        let r = client.post("/api/users", new_user()).await;
        assert_eq!((r.status, r.body["code"].as_str()), (500, Some("internal")));
        assert_eq!(t.count("users").await, 0, "[{}] rolled back", t.name);
        assert_eq!(client.get("/api/users").await.status, 200, "the server keeps serving");
        t
    })
    .await;
}

#[tokio::test]
async fn leaked_db_fails_loudly() {
    each_backend(ddl, |t| async move {
        let (client, state) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .insert()
                .with(users_insert)
                .transaction()
                .after_insert(leak_db);
        });
        assert_eq!(client.post("/api/users", new_user()).await.status, 201);
        let leaked = state
            .leaked
            .lock()
            .ok()
            .and_then(|mut l| l.take())
            .expect("leaked db");
        let err = leaked
            .count(&SelectQuery::new(&users::TABLE))
            .await
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("the request transaction is already finished"), "[{}] {err}", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn before_query_hook_narrows_show() {
    each_backend(ddl, |t| async move {
        let (client, _) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.insert().with(users_insert);
            resource.show().before_query(only_ada);
        });
        let ada = client.post("/api/users", new_user()).await.body["id"]
            .as_i64()
            .unwrap_or_default();
        let bob = client
            .post("/api/users", json!({ "email": "b@x.io", "name": "bob" }))
            .await
            .body["id"]
            .as_i64()
            .unwrap_or_default();
        assert_eq!(client.get(&format!("/api/users/{ada}")).await.status, 200);
        assert_eq!(client.get(&format!("/api/users/{bob}")).await.status, 404, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn programmer_errors_are_500_and_write_nothing() {
    each_backend(ddl, |t| async move {
        let (client, _) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .insert()
                .with(users_insert)
                .before_insert(add_non_column);
            resource.delete().before_query(wrong_type_filter);
        });
        let r = client.post("/api/users", new_user()).await;
        assert_eq!(r.status, 500, "a form key that is not a column never becomes SQL");
        assert_eq!(t.count("users").await, 0);
        assert_eq!(client.delete("/api/users/1").await.status, 500, "where_eq type mismatch");
        t
    })
    .await;
}

#[tokio::test]
async fn commit_events_on_read_endpoints() {
    each_backend(ddl, |t| async move {
        let (client, state) = client(&t, |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.insert().with(users_insert);
            resource
                .paginate(PerPage { default: 10, min: 10, max: 10 })
                .after_commit_event(count_page);
        });
        client.post("/api/users", new_user()).await;
        assert_eq!(client.get("/api/users").await.status, 200);
        eventually("paginate commit event", || state.has("page total 1")).await;
        t
    })
    .await;
}
