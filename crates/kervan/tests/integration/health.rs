//! `api.health(..)`: live and ready answers, checks, what they reveal, startup errors.

use std::sync::Arc;

use crate::common::each_backend;
use crate::common::schema::{ddl, users};
use kervan::prelude::*;
use kervan::search::MemoryEngine;
use kervan::{RequestCtx, route};
use serde_json::json;

struct State {
    mailer_up: bool,
}

async fn mailer(state: Arc<State>) -> Result<(), String> {
    if state.mailer_up { Ok(()) } else { Err("smtp.internal:25 refused the connection".into()) }
}

async fn deny(_: RequestCtx<State>) -> HookResult<RequestCtx<State>> {
    Err(ApiError::unauthorized("auth.required", "Sign in.").into())
}

#[tokio::test]
async fn live_and_ready_answer_without_the_apps_middlewares() {
    each_backend(ddl, |t| async move {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), State { mailer_up: true });
        api.prefix("/api");
        api.resource("users", &users::TABLE).middleware(deny).show();
        api.health("/health").check("mailer", mailer);
        let client = api.build().expect("build").test_client();

        let live = client.get("/api/health/live").await;
        assert_eq!((live.status, live.body.clone()), (200, json!({ "status": "ok" })), "[{}]", t.name);
        let ready = client.get("/api/health/ready").await;
        assert_eq!(ready.status, 200, "[{}] {}", t.name, ready.text);
        assert_eq!(ready.body, json!({ "status": "ok", "checks": { "db": "ok", "mailer": "ok" } }), "[{}]", t.name);
        assert_eq!(ready.header("cache-control").as_deref(), Some("no-store"), "[{}]", t.name);
        assert_eq!(
            client.get("/api/users/1").await.status,
            401,
            "[{}] the middleware still guards the resource",
            t.name
        );
        t
    })
    .await;
}

#[tokio::test]
async fn a_failed_check_is_503_and_reveals_no_error_text() {
    each_backend(ddl, |t| async move {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), State { mailer_up: false });
        api.health("/health").check("mailer", mailer);
        let client = api.build().expect("build").test_client();
        let ready = client.get("/health/ready").await;
        assert_eq!(ready.status, 503, "[{}]", t.name);
        assert_eq!(
            ready.body,
            json!({ "status": "unavailable", "checks": { "db": "ok", "mailer": "failed" } }),
            "[{}]",
            t.name
        );
        assert!(!ready.text.contains("smtp"), "[{}] {}", t.name, ready.text);
        assert_eq!(client.get("/health/live").await.status, 200, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_closed_database_is_not_ready() {
    let dir = tempfile::tempdir().expect("dir");
    let db = Database::connect(&format!("sqlite://{}", dir.path().join("h.db").display()))
        .await
        .expect("sqlite");
    let mut api = Api::new(AppConfig::default(), db.clone(), State { mailer_up: true });
    api.health("/health");
    let client = api.build().expect("build").test_client();
    assert_eq!(client.get("/health/ready").await.status, 200);
    db.close().await;
    let ready = client.get("/health/ready").await;
    assert_eq!(
        (ready.status, ready.body.clone()),
        (503, json!({ "status": "unavailable", "checks": { "db": "failed" } }))
    );
}

#[tokio::test]
async fn the_search_check_follows_the_engine() {
    let engine = Arc::new(MemoryEngine::new());
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), State { mailer_up: true });
    api.search_engine_shared(engine.clone());
    api.health("/health").check_search();
    let client = api.build().expect("build").test_client();
    assert_eq!(client.get("/health/ready").await.body["checks"]["search"], "ok");
    engine.set_available(false);
    let ready = client.get("/health/ready").await;
    assert_eq!((ready.status, ready.body["checks"]["search"].as_str()), (503, Some("failed")));
}

async fn mine(_: RequestCtx<()>) -> Result<Response, Halt> {
    Ok(Response::text(StatusCode::OK, "mine"))
}

#[tokio::test]
async fn startup_errors() {
    let errors = |api: Api<()>| api.build().err().expect("build fails").to_string();

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.health("/health");
    api.health("health/")
        .check_search()
        .check("db", |_| async { Ok(()) });
    let text = errors(api);
    // twice, the path, check_search without an engine, the name `db`
    assert_eq!(text.matches("KERVAN-E101").count(), 4, "{text}");

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.prefix("/api");
    api.route(route::get("/health/ready")).handler(mine);
    api.health("/health");
    let text = errors(api);
    assert!(text.contains("KERVAN-E030"), "{text}");
}
