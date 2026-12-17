//! `Api::scope(&TABLE, f)`: a table's row scope narrows every query Kervan makes for a client on
//! that table (lists, show, update, patch, delete, search, includes, parent checks). Inserts are
//! not touched. On every backend.

use std::sync::Arc;

use crate::common::schema::relations::{POST_AUTHOR, USER_POSTS};
use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::search::MemoryEngine;
use kervan::testing::TestClient;
use kervan::{BuiltApp, ListQuery};
use serde_json::{Value, json};

const INDEX: SearchIndex = SearchIndex::new("posts", &posts::TABLE)
    .fields(&[posts::TITLE])
    .keys(&[posts::USER_ID])
    .soft_delete(posts::DELETED_AT);

const PAGE: PerPage = PerPage { default: 10, min: 1, max: 50 };

/// `x-user: 1` sees their own posts, `x-user: admin` every post, `x-user: nobody` none;
/// no header is a 401.
async fn own_posts(ctx: ScopeCtx<()>) -> ScopeResult {
    match ctx.req.header("x-user") {
        None => Err(ApiError::unauthorized("auth.required", "Unauthorized").into()),
        Some("admin") => Ok(Scope::all()),
        Some("nobody") => Ok(Scope::none()),
        Some(id) => Ok(Scope::where_eq(posts::USER_ID, id.parse::<i64>().unwrap_or(0))),
    }
}

/// An async scope that reads the database: the user is found by the `x-email` header.
async fn by_email(ctx: ScopeCtx<()>) -> ScopeResult {
    let email = ctx.req.header("x-email").unwrap_or_default().to_string();
    let mut query = SelectQuery::new(&users::TABLE);
    query.where_eq(users::EMAIL, email)?;
    let ids: Vec<Value> = ctx
        .db
        .all(&query)
        .await?
        .iter()
        .filter_map(|r| r.get(users::ID).cloned())
        .collect();
    Ok(Scope::where_in(posts::USER_ID, ids))
}

/// A user sees only their own user row (for the parent check of `/users/{id}/posts`).
async fn self_only(ctx: ScopeCtx<()>) -> ScopeResult {
    match ctx.req.header("x-user") {
        Some("admin") => Ok(Scope::all()),
        Some(id) => Ok(Scope::where_eq(users::ID, id.parse::<i64>().unwrap_or(0))),
        None => Ok(Scope::none()),
    }
}

/// A hook that throws the query away: the scope still applies.
async fn replace_query(mut ctx: ListQuery<()>) -> HookResult<ListQuery<()>> {
    ctx.query = SelectQuery::new(&posts::TABLE);
    Ok(ctx)
}

fn app(t: &TestDb, scope_users: bool) -> BuiltApp<()> {
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let mut api = Api::new(config, t.db.clone(), ());
    api.prefix("/api")
        .search_engine_shared(Arc::new(MemoryEngine::new()));
    api.scope(&posts::TABLE, own_posts);
    if scope_users {
        api.scope(&users::TABLE, self_only);
    }
    let users_r = api.resource("users", &users::TABLE);
    users_r.insert().fillable([users::EMAIL, users::NAME]);
    users_r.show().include_spec(
        Include::new(USER_POSTS, View::raw(&posts::TABLE))
            .soft_delete(posts::DELETED_AT)
            .unlimited("a few posts"),
    );
    let posts_r = api.resource("posts", &posts::TABLE);
    posts_r.soft_delete(posts::DELETED_AT);
    posts_r
        .insert()
        .fillable([posts::TITLE, posts::USER_ID])
        .sync_search(&INDEX);
    posts_r
        .paginate(PAGE)
        .include_spec(Include::new(POST_AUTHOR, View::raw(&users::TABLE)));
    posts_r.list_all().before_query(replace_query);
    posts_r.show();
    posts_r
        .update()
        .fillable([posts::TITLE])
        .sync_search(&INDEX);
    posts_r.patch().fillable([posts::TITLE]).sync_search(&INDEX);
    posts_r.delete().sync_search(&INDEX);
    posts_r.search(&INDEX, PAGE);
    let nested = api.resource("posts", &posts::TABLE);
    nested.soft_delete(posts::DELETED_AT).under(
        Parent::new("users", users::ID)
            .param("user_id")
            .link(posts::USER_ID),
    );
    nested.paginate(PAGE);
    api.build().expect("build")
}

/// Ada (1) wrote "Ada one" and "Ada two"; Bob (2) wrote "Bob one".
async fn seed(app: &BuiltApp<()>) {
    let client = app.test_client().with_header("x-user", "admin");
    for (email, name) in [("ada@x.io", "Ada"), ("bob@x.io", "Bob")] {
        let r = client
            .post("/api/users", json!({ "email": email, "name": name }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    for (title, user) in [("Ada one", 1), ("Ada two", 1), ("Bob one", 2)] {
        let r = client
            .post("/api/posts", json!({ "title": title, "user_id": user }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    app.search_settled().await;
}

fn titles(body: &Value) -> Vec<String> {
    let rows = body.get("data").unwrap_or(body);
    rows.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r["title"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn as_user(app: &BuiltApp<()>, user: &str) -> TestClient {
    app.test_client().with_header("x-user", user)
}

#[tokio::test]
async fn lists_and_items_show_only_the_rows_in_scope() {
    each_backend(ddl, |t| async move {
        let app = app(&t, false);
        seed(&app).await;
        let ada = as_user(&app, "1");
        let bob = as_user(&app, "2");

        let r = ada.get("/api/posts").await;
        assert_eq!(titles(&r.body), ["Ada one", "Ada two"], "[{}] {}", t.name, r.text);
        assert_eq!(r.body["pagination"]["total"], 2, "[{}] the count is scoped too", t.name);
        assert_eq!(titles(&bob.get("/api/posts").await.body), ["Bob one"]);
        assert_eq!(titles(&as_user(&app, "admin").get("/api/posts").await.body).len(), 3);
        assert!(titles(&as_user(&app, "nobody").get("/api/posts").await.body).is_empty());

        assert_eq!(ada.get("/api/posts/1").await.status, 200);
        let r = bob.get("/api/posts/1").await;
        assert_eq!((r.status, r.body["code"].clone()), (404, json!("item.not_found")), "[{}]", t.name);
        assert_eq!(
            bob.put("/api/posts/1", json!({ "title": "x" }))
                .await
                .status,
            404
        );
        assert_eq!(
            bob.patch("/api/posts/1", json!({ "title": "x" }))
                .await
                .status,
            404
        );
        assert_eq!(bob.delete("/api/posts/1").await.status, 404);
        assert_eq!(ada.get("/api/posts/1").await.body["title"], "Ada one", "[{}] unchanged", t.name);
        assert_eq!(
            ada.patch("/api/posts/1", json!({ "title": "Ada 1" }))
                .await
                .status,
            200
        );

        let r = app.test_client().get("/api/posts").await;
        assert_eq!(r.status, 401, "[{}] the scope's error is the answer", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_hook_cannot_take_the_scope_away() {
    each_backend(ddl, |t| async move {
        let app = app(&t, false);
        seed(&app).await;
        let r = as_user(&app, "2").get("/api/posts/all").await;
        assert_eq!(titles(&r.body), ["Bob one"], "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn includes_get_the_scope_of_their_table() {
    each_backend(ddl, |t| async move {
        let app = app(&t, false);
        seed(&app).await;
        let r = as_user(&app, "2").get("/api/users/1?with=posts").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["posts"], json!([]), "[{}] Bob sees none of Ada's posts", t.name);
        let r = as_user(&app, "1").get("/api/users/1?with=posts").await;
        assert_eq!(titles(&r.body["posts"]), ["Ada one", "Ada two"], "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_parent_outside_its_scope_is_a_404() {
    each_backend(ddl, |t| async move {
        let app = app(&t, true);
        seed(&app).await;
        let r = as_user(&app, "1").get("/api/users/1/posts").await;
        assert_eq!(titles(&r.body), ["Ada one", "Ada two"], "[{}] {}", t.name, r.text);
        let r = as_user(&app, "1").get("/api/users/2/posts").await;
        assert_eq!(r.status, 404, "[{}] Bob's user row is outside Ada's scope", t.name);
        // The include of the author: users are scoped too.
        let r = as_user(&app, "admin").get("/api/posts?with=author").await;
        assert_eq!(r.body["data"][0]["author"]["name"], "Ada", "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn search_counts_and_returns_only_the_rows_in_scope() {
    each_backend(ddl, |t| async move {
        let app = app(&t, false);
        seed(&app).await;
        let r = as_user(&app, "2").get("/api/posts/search?text=one").await;
        assert_eq!(titles(&r.body), ["Bob one"], "[{}] {}", t.name, r.text);
        assert_eq!(r.body["pagination"]["total"], 1, "[{}] the engine got the scope", t.name);
        let r = as_user(&app, "nobody")
            .get("/api/posts/search?text=one")
            .await;
        assert_eq!((r.status, titles(&r.body).len()), (200, 0), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn a_scope_may_read_the_database() {
    each_backend(ddl, |t| async move {
        let app = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api").scope(&posts::TABLE, by_email);
            api.resource("posts", &posts::TABLE).list_all();
            api.build().expect("build")
        };
        seed(&self::app(&t, false)).await;
        let client = app.test_client();
        let r = client
            .with_header("x-email", "bob@x.io")
            .get("/api/posts/all")
            .await;
        assert_eq!(titles(&r.body), ["Bob one"], "[{}] {}", t.name, r.text);
        let r = client
            .with_header("x-email", "who@x.io")
            .get("/api/posts/all")
            .await;
        assert!(titles(&r.body).is_empty(), "[{}] no user: no row", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn explain_shows_the_scope_where_it_runs() {
    each_backend(ddl, |t| async move {
        let app = app(&t, true);
        seed(&app).await;
        let label = "> scope integration::scope::own_posts";
        for (method, path, url) in [
            ("GET", "/api/posts", "/api/posts?with=author"),
            ("GET", "/api/posts/{id}", "/api/posts/1"),
            ("GET", "/api/users/{user_id}/posts", "/api/users/1/posts"),
        ] {
            let route = app
                .routes()
                .into_iter()
                .find(|r| r.method == method && r.path == path)
                .expect("route");
            assert!(route.step_labels().iter().any(|l| l == label), "{path}: {:?}", route.step_labels());
            let r = as_user(&app, "1").get(url).await;
            assert_eq!(r.steps(), route.step_labels(), "[{}] {path}", t.name);
        }
        let route = app
            .routes()
            .into_iter()
            .find(|r| r.method == "GET" && r.path == "/api/users/{user_id}/posts")
            .expect("route");
        assert!(
            route
                .step_labels()
                .iter()
                .any(|l| l == "> scope integration::scope::self_only")
        );
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_what_a_scope_cannot_guard() {
    const SHARED: CacheScope = CacheScope::new("everyone");
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api")
            .cache_store(MemoryStore::new())
            .cache_scopes(SHARED, []);
        api.scope(&posts::TABLE, own_posts);
        api.scope(&posts::TABLE, own_posts); // KERVAN-E083
        let posts_r = api.resource("posts", &posts::TABLE);
        posts_r
            .upsert()
            .fillable([posts::TITLE])
            .conflict_on([posts::TITLE]); // KERVAN-E084: no .unscoped(..)
        posts_r.list_all().cache(Cache::ttl(60)); // KERVAN-E085
        let users_r = api.resource("users", &users::TABLE);
        users_r
            .upsert()
            .fillable([users::EMAIL])
            .conflict_on([users::EMAIL])
            .unscoped("users have no scope"); // KERVAN-E084
        users_r
            .show()
            .include_spec(Include::new(USER_POSTS, View::raw(&posts::TABLE)).unlimited("few"))
            .cache(Cache::ttl(60)); // KERVAN-E085: the include reads posts
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(codes, ["KERVAN-E083", "KERVAN-E084", "KERVAN-E084", "KERVAN-E085", "KERVAN-E085"], "{errors}");

    const PER_USER: CacheScope = CacheScope::new("per_user").header("x-user");
    let ok = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.cache_store(MemoryStore::new())
            .cache_scopes(PER_USER, []);
        api.scope(&posts::TABLE, own_posts);
        let posts_r = api.resource("posts", &posts::TABLE);
        posts_r.list_all().cache(Cache::ttl(60));
        posts_r
            .upsert()
            .fillable([posts::TITLE, posts::USER_ID])
            .conflict_on([posts::TITLE, posts::USER_ID])
            .unscoped("before_upsert sets user_id from the session");
        api.build()
    };
    assert!(ok.is_ok(), "{:?}", ok.err().map(|e| e.to_string()));
}
