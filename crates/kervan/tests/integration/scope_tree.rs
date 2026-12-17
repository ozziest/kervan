//! A row scope as a condition tree: OR groups and `where_in_select`, on every backend, in the
//! narrowed queries, the parent checks, includes and the search engine.

use std::sync::Arc;

use crate::common::schema::relations::USER_POSTS;
use crate::common::schema::{comments, ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::BuiltApp;
use kervan::prelude::*;
use kervan::search::MemoryEngine;
use serde_json::{Value, json};

const INDEX: SearchIndex = SearchIndex::new("posts", &posts::TABLE)
    .fields(&[posts::TITLE])
    .keys(&[posts::ID, posts::USER_ID]);

const PAGE: PerPage = PerPage { default: 10, min: 1, max: 50 };

/// A user sees the posts they wrote, OR the posts shared with them: a comment `share:<id>` on a
/// post shares it. `x-hide: <id>` hides posts with a `hide:<id>` comment (`NOT IN (SELECT ..)`).
async fn own_or_shared(ctx: ScopeCtx<()>) -> ScopeResult {
    let me: i64 = ctx
        .req
        .header("x-user")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| ApiError::unauthorized("auth.required", "Unauthorized"))?;
    let visible = Scope::any([
        Scope::where_eq(posts::USER_ID, me),
        Scope::where_in_select(posts::ID, comments::POST_ID, Scope::where_eq(comments::BODY, format!("share:{me}"))),
    ]);
    Ok(match ctx.req.header("x-hide") {
        Some(_) => visible.and(Scope::where_not_in_select(
            posts::ID,
            comments::POST_ID,
            Scope::where_like(comments::BODY, format!("hide:{me}")),
        )),
        None => visible,
    })
}

fn app(t: &TestDb) -> BuiltApp<()> {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api")
        .search_engine_shared(Arc::new(MemoryEngine::new()));
    api.scope(&posts::TABLE, own_or_shared);
    let users_r = api.resource("users", &users::TABLE);
    users_r.insert().fillable([users::EMAIL, users::NAME]);
    users_r
        .show()
        .include_spec(Include::new(USER_POSTS, View::raw(&posts::TABLE)).unlimited("a few posts"));
    let posts_r = api.resource("posts", &posts::TABLE);
    posts_r
        .insert()
        .fillable([posts::TITLE, posts::USER_ID])
        .sync_search(&INDEX);
    posts_r.paginate(PAGE);
    posts_r.show();
    posts_r.search(&INDEX, PAGE);
    api.build().expect("build")
}

/// Ada (1): "Ada one", "Ada two"; Bob (2): "Bob one", "Bob two". "Bob one" is shared with Ada,
/// "Bob two" is shared with Ada and hidden by her.
async fn seed(t: &TestDb, app: &BuiltApp<()>) {
    for (email, name) in [("ada@x.io", "Ada"), ("bob@x.io", "Bob")] {
        let r = app
            .test_client()
            .post("/api/users", json!({ "email": email, "name": name }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    for (title, user) in [("Ada one", 1), ("Ada two", 1), ("Bob one", 2), ("Bob two", 2)] {
        let r = app
            .test_client()
            .with_header("x-user", &user.to_string())
            .post("/api/posts", json!({ "title": title, "user_id": user }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    t.exec("INSERT INTO comments (post_id, body) VALUES (3, 'share:1'); INSERT INTO comments (post_id, body) VALUES (4, 'share:1'); INSERT INTO comments (post_id, body) VALUES (4, 'hide:1')")
        .await;
    app.search_settled().await;
}

fn titles(body: &Value) -> Vec<String> {
    let rows = body.get("data").unwrap_or(body);
    let mut out: Vec<String> = rows
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r["title"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

#[tokio::test]
async fn or_and_subqueries_narrow_every_read() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&t, &app).await;
        let ada = app.test_client().with_header("x-user", "1");
        let bob = app.test_client().with_header("x-user", "2");

        let r = ada.get("/api/posts").await;
        assert_eq!(titles(&r.body), ["Ada one", "Ada two", "Bob one", "Bob two"], "[{}] {}", t.name, r.text);
        assert_eq!(r.body["pagination"]["total"], 4, "[{}]", t.name);
        assert_eq!(titles(&bob.get("/api/posts").await.body), ["Bob one", "Bob two"], "[{}]", t.name);

        assert_eq!(ada.get("/api/posts/3").await.status, 200, "[{}] shared with Ada", t.name);
        assert_eq!(bob.get("/api/posts/1").await.status, 404, "[{}] not shared with Bob", t.name);

        // NOT IN (SELECT ..) on top, joined with AND
        let hiding = ada.clone().with_header("x-hide", "1");
        assert_eq!(titles(&hiding.get("/api/posts").await.body), ["Ada one", "Ada two", "Bob one"], "[{}]", t.name);

        // the client's `?q=` narrows further, it cannot widen
        let r = bob.get("/api/posts?q={\"user_id\":1}").await;
        assert!(titles(&r.body).is_empty(), "[{}] {}", t.name, r.text);

        // includes: Bob's posts as Ada sees them
        let r = ada.get("/api/users/2?with=posts").await;
        assert_eq!(titles(&r.body["posts"]), ["Bob one", "Bob two"], "[{}] {}", t.name, r.text);
        let r = bob.get("/api/users/1?with=posts").await;
        assert!(titles(&r.body["posts"]).is_empty(), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn the_engine_gets_the_subquery_as_a_list() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&t, &app).await;
        let ada = app.test_client().with_header("x-user", "1");
        let r = ada.get("/api/posts/search?text=one").await;
        assert_eq!(titles(&r.body), ["Ada one", "Bob one"], "[{}] {}", t.name, r.text);
        assert_eq!(r.body["pagination"]["total"], 2, "[{}] the total is scoped", t.name);
        let r = ada
            .clone()
            .with_header("x-hide", "1")
            .get("/api/posts/search?text=two")
            .await;
        assert_eq!(titles(&r.body), ["Ada two"], "[{}] {}", t.name, r.text);
        t
    })
    .await;
}
