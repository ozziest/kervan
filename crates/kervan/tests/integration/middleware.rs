//! Resource and endpoint middlewares, on both backends.

use std::sync::{Arc, Mutex};

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use kervan::{BeforeInsert, RequestCtx};
use serde_json::json;

#[derive(Clone, Default)]
struct State {
    log: Arc<Mutex<Vec<String>>>,
}

impl State {
    fn push(&self, entry: &str) {
        if let Ok(mut log) = self.log.lock() {
            log.push(entry.to_string());
        }
    }
    fn entries(&self) -> Vec<String> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

type Ctx = RequestCtx<State>;

/// What `require_token` stores for later steps.
#[derive(Clone)]
struct Caller {
    age: i64,
}

async fn resource_mw(ctx: Ctx) -> HookResult<Ctx> {
    ctx.state.push("resource");
    Ok(ctx)
}

async fn endpoint_mw(ctx: Ctx) -> HookResult<Ctx> {
    ctx.state.push("endpoint");
    Ok(ctx)
}

async fn require_token(mut ctx: Ctx) -> HookResult<Ctx> {
    if ctx.req.bearer_token() != Some("secret") {
        return Err(ApiError::unauthorized("auth.required", "Unauthorized").into());
    }
    ctx.req.insert_extension(Caller { age: 42 });
    Ok(ctx)
}

async fn answer_early(ctx: Ctx) -> HookResult<Ctx> {
    match ctx.req.query_param("ping") {
        Some(_) => Err(Halt::respond(Response::text(StatusCode::OK, "pong"))),
        None => Ok(ctx),
    }
}

async fn panics(_ctx: Ctx) -> HookResult<Ctx> {
    panic!("middleware bug")
}

async fn age_from_caller(mut ctx: BeforeInsert<State>) -> HookResult<BeforeInsert<State>> {
    let caller = ctx
        .req
        .extension::<Caller>()
        .ok_or_else(|| Halt::internal("require_token is not on this route"))?;
    ctx.form.set(users::AGE, caller.age);
    Ok(ctx)
}

fn client(t: &TestDb, resource: impl FnOnce(&mut Api<State>)) -> (kervan::BuiltApp<State>, TestClient, State) {
    let state = State::default();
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

fn new_user() -> Value {
    json!({ "email": "ada@example.com", "name": "Ada" })
}

#[tokio::test]
async fn resource_middlewares_run_before_endpoint_middlewares() {
    each_backend(ddl, |t| async move {
        let resource = |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.middleware(resource_mw);
            resource
                .paginate(PerPage { default: 10, min: 10, max: 10 })
                .middleware(endpoint_mw);
            resource.show();
        };
        let (_, client, state) = client(&t, resource);

        assert_eq!(client.get("/api/users").await.status, 200);
        assert_eq!(state.entries(), ["resource", "endpoint"], "[{}]", t.name);

        // The resource middleware also runs on endpoints without their own.
        assert_eq!(client.get("/api/users/1").await.status, 404);
        assert_eq!(state.entries(), ["resource", "endpoint", "resource"], "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_rejecting_middleware_stops_before_the_transaction() {
    each_backend(ddl, |t| async move {
        let resource = |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .insert()
                .transaction()
                .middleware(require_token)
                .fillable([users::EMAIL, users::NAME]);
        };
        let (_, client, _) = client(&t, resource);

        let r = client.post("/api/users", new_user()).await;
        assert_eq!((r.status, r.body["code"].as_str()), (401, Some("auth.required")), "[{}]", t.name);
        let middleware = "> middleware integration::middleware::require_token";
        assert_eq!(r.steps(), [middleware], "[{}] no transaction was opened", t.name);
        assert_eq!(t.count("users").await, 0);

        let r = client
            .with_header("authorization", "Bearer secret")
            .post("/api/users", new_user())
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.steps().first().map(String::as_str), Some(middleware));
        assert_eq!(r.steps().get(1).map(String::as_str), Some("transaction.open"));
        t
    })
    .await;
}

#[tokio::test]
async fn hooks_read_what_a_middleware_stored() {
    each_backend(ddl, |t| async move {
        let resource = |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.middleware(require_token);
            resource
                .insert()
                .fillable([users::EMAIL, users::NAME])
                .before_insert(age_from_caller);
        };
        let (_, client, _) = client(&t, resource);

        let r = client
            .with_header("authorization", "Bearer secret")
            .post("/api/users", new_user())
            .await;
        assert_eq!((r.status, &r.body["age"]), (201, &json!(42)), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn a_middleware_can_answer_by_itself() {
    each_backend(ddl, |t| async move {
        let resource = |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource
                .paginate(PerPage { default: 10, min: 10, max: 10 })
                .middleware(answer_early);
        };
        let (_, client, _) = client(&t, resource);

        let r = client.get("/api/users?ping").await;
        assert_eq!((r.status, r.text.as_str()), (200, "pong"), "[{}]", t.name);
        assert_eq!(client.get("/api/users").await.body["data"], json!([]));
        t
    })
    .await;
}

#[tokio::test]
async fn a_panicking_middleware_is_a_500() {
    each_backend(ddl, |t| async move {
        let resource = |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.middleware(panics);
            resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        };
        let (_, client, _) = client(&t, resource);

        let r = client.get("/api/users").await;
        assert_eq!((r.status, r.body["code"].as_str()), (500, Some("internal")), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn explain_lists_middlewares_first() {
    each_backend(ddl, |t| async move {
        let resource = |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.middleware(resource_mw);
            resource.show().transaction().middleware(endpoint_mw);
        };
        let (app, client, _) = client(&t, resource);

        let route = app
            .routes()
            .into_iter()
            .find(|r| r.method == "GET")
            .expect("route");
        let labels = route.step_labels();
        assert_eq!(
            labels[..3],
            [
                "> middleware integration::middleware::resource_mw",
                "> middleware integration::middleware::endpoint_mw",
                "transaction.open"
            ]
        );
        // What runs is what explain says (404 ends with a rollback instead of a commit).
        let mut steps = client.get("/api/users/1").await.steps();
        assert_eq!(steps.pop().as_deref(), Some("transaction.rollback"), "[{}]", t.name);
        assert_eq!(steps[..], labels[..labels.len() - 1], "[{}]", t.name);
        t
    })
    .await;
}
