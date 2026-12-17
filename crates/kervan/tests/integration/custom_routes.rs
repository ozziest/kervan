//! Custom routes (`kervan::route`) at app, version and resource level. On both backends.

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::RequestCtx;
use kervan::prelude::*;
use kervan::route;
use kervan::testing::TestClient;
use serde_json::json;

type Ctx = RequestCtx<()>;

async fn health(_ctx: Ctx) -> Result<Response, Halt> {
    Ok(Response::text(StatusCode::OK, "ok"))
}

/// Writes a user, then fails when asked: inside `.transaction()` the write is undone.
async fn signup(ctx: Ctx) -> Result<Response, Halt> {
    let user = Record::new()
        .with(users::EMAIL, "ada@x.io")
        .with(users::NAME, "Ada");
    let stored = ctx.db.insert(&users::TABLE, &user).await?;
    if ctx.req.query_param("fail").is_some() {
        return Err(ApiError::bad_request("test.changed_mind", "Changed my mind.").into());
    }
    Ok(Response::created(stored.into_json()))
}

async fn stats(ctx: Ctx) -> Result<Response, Halt> {
    let endpoint = ctx
        .endpoint
        .ok_or_else(|| Halt::internal("stats runs on a resource"))?;
    let total = ctx.db.count(&SelectQuery::new(endpoint.table)).await?;
    Ok(Response::ok(json!({ "table": endpoint.table.name, "total": total })))
}

async fn rename(ctx: Ctx) -> Result<Response, Halt> {
    let id = ctx
        .req
        .param("id")
        .and_then(|id| id.parse::<i64>().ok())
        .ok_or_else(|| ApiError::bad_request("test.bad_id", "bad id"))?;
    let updated = ctx
        .db
        .update(&users::TABLE, id, &Record::new().with(users::NAME, "Renamed"))
        .await?;
    let updated = updated.ok_or_else(|| ApiError::not_found("test.no_user", "no such user"))?;
    Ok(Response::ok(updated.into_json()))
}

async fn boom(_ctx: Ctx) -> Result<Response, Halt> {
    panic!("handler bug")
}

async fn tag_admin(ctx: Ctx) -> HookResult<Ctx> {
    match ctx.req.header("x-admin") {
        Some("yes") => Ok(ctx),
        _ => Err(ApiError::forbidden("auth.forbidden", "Forbidden").into()),
    }
}

fn app(t: &TestDb) -> (kervan::BuiltApp<()>, TestClient) {
    let resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource.middleware(tag_admin);
        resource.show();
        resource.route(route::get("/stats")).handler(stats);
        resource
            .route(route::post("/{id}/rename"))
            .transaction()
            .handler(rename);
    };
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let app = {
        let mut api = Api::new(config, t.db.clone(), ());
        api.prefix("/api");
        api.route(route::post("/signup"))
            .transaction()
            .handler(signup);
        api.route(route::get("/boom")).handler(boom);
        (resource)(&mut api);
        api.route(route::get("/health")).handler(health);
        api.build().expect("build")
    };
    let client = app.test_client();
    (app, client)
}

#[tokio::test]
async fn routes_at_every_level() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let r = client.get("/api/health").await;
        assert_eq!((r.status, r.text.as_str()), (200, "ok"), "[{}] app level, under the prefix", t.name);

        let r = client.post("/api/signup", json!({})).await;
        assert_eq!((r.status, &r.body["name"]), (201, &json!("Ada")), "[{}] {}", t.name, r.text);

        let admin = client.with_header("x-admin", "yes");
        assert_eq!(client.get("/api/users/stats").await.status, 403, "[{}] the resource middleware runs", t.name);
        let r = admin.get("/api/users/stats").await;
        assert_eq!(r.body, json!({ "table": "users", "total": 1 }), "[{}] {}", t.name, r.text);
        assert_eq!(admin.get("/api/users/1").await.status, 200, "[{}] /stats and /{{id}} coexist", t.name);

        let r = admin.post("/api/users/1/rename", json!({})).await;
        assert_eq!(r.body["name"], "Renamed", "[{}] {}", t.name, r.text);
        assert_eq!(admin.post("/api/users/9/rename", json!({})).await.status, 404);
        t
    })
    .await;
}

#[tokio::test]
async fn the_wrapper_still_protects_custom_code() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let r = client.post("/api/signup?fail", json!({})).await;
        assert_eq!((r.status, r.body["code"].as_str()), (400, Some("test.changed_mind")), "[{}]", t.name);
        assert_eq!(t.count("users").await, 0, "[{}] the INSERT was rolled back", t.name);
        assert_eq!(r.steps().last().map(String::as_str), Some("transaction.rollback"));

        let r = client.get("/api/boom").await;
        assert_eq!((r.status, r.body["code"].as_str()), (500, Some("internal")), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn explain_names_the_handler() {
    each_backend(ddl, |t| async move {
        let (app, client) = app(&t);
        let text = app.explain("POST", "/api/signup").unwrap_or_default();
        let expected = [
            "POST /api/signup  - · custom → integration::custom_routes::signup",
            "  table        -",
            "  transaction  yes",
            "  steps",
            "     1  transaction.open",
            "     2  ▸ handler integration::custom_routes::signup",
            "     3  transaction.commit",
        ];
        assert_eq!(text.lines().collect::<Vec<_>>(), expected, "\n{text}");

        let route = app
            .routes()
            .into_iter()
            .find(|r| r.path == "/api/users/stats")
            .expect("route");
        assert_eq!(route.table, "users");
        let r = client
            .with_header("x-admin", "yes")
            .get("/api/users/stats")
            .await;
        assert_eq!(r.steps(), route.step_labels(), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_bad_paths_and_conflicts() {
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        api.route(route::get("login")).handler(health);
        let resource = api.resource("users", &users::TABLE);
        resource.show();
        resource.route(route::get("/{id}")).handler(health);
        api.route(route::get("/a b")).handler(health);
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(codes, ["KERVAN-E003", "KERVAN-E003", "KERVAN-E030"], "{errors}");
}

#[tokio::test]
async fn slash_route_is_the_resource_path_itself() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.prefix("/api");
    api.resource("users", &users::TABLE)
        .route(route::post("/"))
        .handler(health);
    let client = api.build().expect("build").test_client();
    assert_eq!(client.post("/api/users", json!({})).await.status, 200);
    assert_eq!(client.post("/api/users/", json!({})).await.status, 404);
}

#[tokio::test]
async fn slash_route_conflicts_with_insert() {
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        let resource = api.resource("users", &users::TABLE);
        resource.insert();
        resource.route(route::post("/")).handler(health);
        api.build().err().expect("build must fail")
    };
    assert_eq!(errors.codes(), ["KERVAN-E030"], "{errors}");
}
