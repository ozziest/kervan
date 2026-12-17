//! Views: hidden columns, map functions, resource/endpoint/version levels. On both backends.

use std::sync::{Arc, Mutex};

use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use kervan::{AfterInsert, EndpointKind};
use serde_json::json;

#[derive(Clone, Default)]
struct State {
    raw_email_seen: Arc<Mutex<Option<String>>>,
}

fn add_label(mut record: Record, _req: &Request) -> Result<Record, Halt> {
    let label = format!("#{} {}", record.require_i64(users::ID)?, record.require_str(users::NAME)?);
    record.set_extra("label", label);
    Ok(record)
}

/// A buggy map that writes the hidden column back: hiding runs last, so it still disappears.
fn leak_email(mut record: Record, _req: &Request) -> Result<Record, Halt> {
    record.set(users::EMAIL, "leaked@x.io");
    Ok(record)
}

fn mark_version(mut record: Record, _req: &Request) -> Result<Record, Halt> {
    record.set_extra("v", 1);
    Ok(record)
}

fn mark_list(mut record: Record, _req: &Request) -> Result<Record, Halt> {
    record.set_extra("listed", true);
    Ok(record)
}

fn refuse(_record: Record, _req: &Request) -> Result<Record, Halt> {
    Err(Halt::internal("view refused"))
}

async fn remember_raw_email(ctx: AfterInsert<State>) -> HookResult<AfterInsert<State>> {
    if let Ok(mut seen) = ctx.state.raw_email_seen.lock() {
        *seen = ctx.item.opt_str(users::EMAIL)?.map(str::to_string);
    }
    Ok(ctx)
}

fn public_user() -> View {
    View::new(&users::TABLE)
        .map(leak_email)
        .hide([users::EMAIL])
}

fn app(t: &TestDb) -> (kervan::BuiltApp<State>, TestClient, State) {
    let state = State::default();
    let users_resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource.view(public_user());
        resource
            .insert()
            .fillable([users::EMAIL, users::NAME])
            .after_insert(remember_raw_email);
        resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        resource.list_all();
        resource.show().view(public_user().map(add_label));
        resource
            .patch()
            .fillable([users::NAME])
            .view(View::raw(&users::TABLE));
    };
    let broken = |api: &mut Api<_>| {
        let resource = api.resource("broken", &users::TABLE);
        resource
            .insert()
            .transaction()
            .fillable([users::EMAIL, users::NAME])
            .view(View::new(&users::TABLE).map(refuse));
    };
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let app = {
        let mut api = Api::new(config, t.db.clone(), state.clone());
        api.prefix("/api");
        api.map_records(mark_version);
        api.map_records_for([EndpointKind::Paginate], mark_list);
        (users_resource)(&mut api);
        (broken)(&mut api);
        api.build().expect("build")
    };
    let client = app.test_client();
    (app, client, state)
}

#[tokio::test]
async fn hidden_columns_never_reach_the_client() {
    each_backend(ddl, |t| async move {
        let (_, client, state) = app(&t);
        let r = client
            .post("/api/users", json!({ "email": "ada@x.io", "name": "Ada" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body.get("email"), None, "[{}] hidden even though a map wrote it back", t.name);
        let raw = state
            .raw_email_seen
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        assert_eq!(raw.as_deref(), Some("ada@x.io"), "[{}] hooks see the raw row", t.name);
        let id = r.body["id"].as_i64().unwrap_or_default();

        let keys: Vec<&str> = r
            .body
            .as_object()
            .into_iter()
            .flat_map(|o| o.keys().map(String::as_str))
            .collect();
        assert_eq!(keys, ["id", "name", "age", "created_at", "updated_at", "v"], "[{}] order kept", t.name);

        let page = client.get("/api/users").await;
        assert_eq!(page.body["data"][0].get("email"), None, "[{}] paginate", t.name);
        let all = client.get("/api/users/all").await;
        assert_eq!(all.body[0].get("email"), None, "[{}] list_all", t.name);
        let shown = client.get(&format!("/api/users/{id}")).await;
        assert_eq!((shown.body.get("email"), &shown.body["label"]), (None, &json!(format!("#{id} Ada"))));
        t
    })
    .await;
}

#[tokio::test]
async fn levels_and_version_maps() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = app(&t);
        let id = client
            .post("/api/users", json!({ "email": "ada@x.io", "name": "Ada" }))
            .await
            .body["id"]
            .clone();

        let patched = client
            .patch(&format!("/api/users/{id}"), json!({ "name": "Ada L." }))
            .await;
        assert_eq!(patched.body["email"], "ada@x.io", "[{}] View::raw on the endpoint wins", t.name);
        assert_eq!(patched.body["v"], 1, "version maps run on every endpoint");

        let page = client.get("/api/users").await;
        assert_eq!((&page.body["data"][0]["v"], &page.body["data"][0]["listed"]), (&json!(1), &json!(true)));
        let all = client.get("/api/users/all").await;
        assert_eq!(all.body[0].get("listed"), None, "[{}] map_records_for paginate only", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_failing_view_rolls_the_write_back() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = app(&t);
        let r = client
            .post("/api/broken", json!({ "email": "ada@x.io", "name": "Ada" }))
            .await;
        assert_eq!(r.status, 500, "[{}] {}", t.name, r.text);
        assert_eq!(t.count("users").await, 0, "[{}] the transaction was rolled back", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn explain_shows_the_view_step() {
    each_backend(ddl, |t| async move {
        let (app, client, _) = app(&t);
        let route = |method: &str, path: &str| {
            app.routes().into_iter().find(|r| r.method == method && r.path == path).expect("route")
        };
        let show = route("GET", "/api/users/{id}");
        let view = show.steps.iter().find(|s| s.label == "view").map(|s| s.detail.clone()).unwrap_or_default();
        assert_eq!(view, "hide: email · map: integration::view::leak_email, integration::view::add_label · app map: integration::view::mark_version");

        let r = client.post("/api/users", json!({ "email": "ada@x.io", "name": "Ada" })).await;
        assert_eq!(r.steps(), route("POST", "/api/users").step_labels(), "[{}] insert", t.name);
        let r = client.get("/api/users").await;
        assert_eq!(r.steps(), route("GET", "/api/users").step_labels(), "[{}] paginate", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_views_of_other_tables() {
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        let resource = api.resource("a", &users::TABLE);
        resource.view(View::new(&posts::TABLE));
        resource.show();
        let resource = api.resource("b", &users::TABLE);
        resource
            .show()
            .view(View::new(&users::TABLE).hide([posts::TITLE]));
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(codes, ["KERVAN-E010", "KERVAN-E021"], "{errors}");
    assert!(
        errors
            .to_string()
            .contains("view: the view is for table posts, but this resource publishes users.")
    );
}
