//! `Api::actor(..)` and `Api::policy(..)`: who is asking, and what they may write. A policy runs
//! on every endpoint that writes its table, after the row is found and before validation. On
//! every backend.

use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::BuiltApp;
use kervan::prelude::*;
use kervan::rules::{max, required};
use serde_json::json;

/// The actor of these tests: `x-user: 1` is user 1, `x-user: admin` an admin, no header a visitor,
/// `x-user: banned` a refused request.
#[derive(Clone, Debug, PartialEq)]
struct Me {
    id: i64,
    admin: bool,
}

async fn load_me(ctx: ActorCtx<()>) -> ActorResult<Me> {
    match ctx.req.header("x-user") {
        None => Ok(None),
        Some("banned") => Err(ApiError::forbidden("account.suspended", "Suspended.").into()),
        Some("admin") => Ok(Some(Me { id: 0, admin: true })),
        Some(id) => Ok(Some(Me { id: id.parse().unwrap_or(-1), admin: false })),
    }
}

/// Any signed-in user may write a post.
async fn signed_in(ctx: PolicyCtx<(), Me>) -> PolicyResult {
    ctx.actor()?;
    Ok(())
}

/// The author or an admin.
async fn author_or_admin(ctx: PolicyCtx<(), Me>) -> PolicyResult {
    let me = ctx.actor()?;
    if me.admin || ctx.item()?.opt_i64(posts::USER_ID)? == Some(me.id) {
        return Ok(());
    }
    Err(Deny::because("post.not_author")
        .note(format!("user {} is not the author", me.id))
        .into())
}

/// Only admins move a post to another user.
async fn admins_only(ctx: PolicyCtx<(), Me>) -> PolicyResult {
    if ctx.actor()?.admin { Ok(()) } else { Err(Deny::because("admins_only").into()) }
}

/// A post titled "secret" may not be deleted, and the client must not learn it exists.
async fn not_secret(ctx: PolicyCtx<(), Me>) -> PolicyResult {
    if ctx.item()?.opt_str(posts::TITLE)? == Some("secret") { Err(Deny::hidden().into()) } else { Ok(()) }
}

fn policy() -> Policy<(), Me> {
    Policy::new(&posts::TABLE)
        .create(signed_in)
        .update(author_or_admin)
        .delete(author_or_admin)
        .delete(not_secret)
        .write_column(posts::USER_ID, admins_only)
}

fn app(t: &TestDb) -> BuiltApp<()> {
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let mut api = Api::new(config, t.db.clone(), ());
    api.prefix("/api");
    api.actor(load_me);
    api.policy(policy());
    let users_r = api.resource("users", &users::TABLE);
    users_r.insert().fillable([users::EMAIL, users::NAME]);
    let posts_r = api.resource("posts", &posts::TABLE);
    posts_r
        .insert()
        .fillable([posts::TITLE, posts::USER_ID])
        .validation(Rules::new().field(posts::TITLE, [required(), max(20)]));
    posts_r
        .paginate(PerPage { default: 10, min: 1, max: 50 })
        .can([Action::Update, Action::Delete]);
    posts_r.show().can([Action::Update]);
    posts_r.patch().fillable([posts::TITLE, posts::USER_ID]);
    posts_r.delete();
    posts_r.bulk_patch().max_items(10).fillable([posts::TITLE]);
    posts_r.bulk_delete().max_items(10);
    api.build().expect("build")
}

/// Ada (1) wrote posts 1 and 3 ("secret"), Bob (2) wrote post 2.
async fn seed(app: &BuiltApp<()>) {
    let admin = app.test_client().with_header("x-user", "admin");
    for (email, name) in [("ada@x.io", "Ada"), ("bob@x.io", "Bob")] {
        let r = admin
            .post("/api/users", json!({ "email": email, "name": name }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    for (title, user) in [("Ada one", 1), ("Bob one", 2), ("secret", 1)] {
        let r = admin
            .post("/api/posts", json!({ "title": title, "user_id": user }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
}

fn as_user(app: &BuiltApp<()>, user: &str) -> kervan::testing::TestClient {
    app.test_client().with_header("x-user", user)
}

#[tokio::test]
async fn create_rules_run_before_validation() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&app).await;

        // A visitor: the policy's `ctx.actor()?` answers 401, before the empty title is seen.
        let r = app.test_client().post("/api/posts", json!({})).await;
        assert_eq!((r.status, r.body["code"].clone()), (401, json!("auth.required")), "[{}] {}", t.name, r.text);

        // Signed in, but `user_id` is guarded by a column rule.
        let r = as_user(&app, "1")
            .post("/api/posts", json!({ "title": "Mine", "user_id": 2 }))
            .await;
        assert_eq!(r.status, 403, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "authorization.denied");
        assert_eq!(r.body["params"], json!({ "reason": "admins_only", "action": "create", "column": "user_id" }));

        // Allowed, so validation runs next.
        let r = as_user(&app, "1")
            .post("/api/posts", json!({ "title": "" }))
            .await;
        assert_eq!((r.status, r.body["code"].clone()), (400, json!("validation")), "[{}] {}", t.name, r.text);

        let r = as_user(&app, "1")
            .post("/api/posts", json!({ "title": "Mine" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn update_and_column_rules_see_the_stored_row() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&app).await;

        let r = as_user(&app, "2")
            .patch("/api/posts/1", json!({ "title": "Bob was here" }))
            .await;
        assert_eq!(r.status, 403, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["params"], json!({ "reason": "post.not_author", "action": "update" }));

        let r = as_user(&app, "1")
            .patch("/api/posts/1", json!({ "title": "Ada 1" }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);

        // The author may change the title, but not hand the post to someone else.
        let r = as_user(&app, "1")
            .patch("/api/posts/1", json!({ "user_id": 2 }))
            .await;
        assert_eq!((r.status, r.body["params"]["column"].clone()), (403, json!("user_id")), "[{}] {}", t.name, r.text);

        let r = as_user(&app, "admin")
            .patch("/api/posts/1", json!({ "user_id": 2 }))
            .await;
        assert_eq!((r.status, r.body["user_id"].clone()), (200, json!(2)), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn delete_rules_run_in_order_and_hidden_is_a_404() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&app).await;

        assert_eq!(as_user(&app, "2").delete("/api/posts/1").await.status, 403, "[{}]", t.name);

        let r = as_user(&app, "1").delete("/api/posts/3").await;
        assert_eq!(r.status, 404, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "item.not_found");
        assert_eq!(r.body["params"], json!({ "table": "posts" }), "the same 404 as a row outside the scope");

        assert_eq!(as_user(&app, "1").delete("/api/posts/1").await.status, 204, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn bulk_writes_check_every_row_first() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&app).await;
        let ada = as_user(&app, "1");

        let r = ada
            .patch("/api/posts/bulk", json!({ "ids": [1, 2], "set": { "title": "Mine now" } }))
            .await;
        assert_eq!(r.status, 403, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["params"]["id"], 2, "[{}] the refused row", t.name);
        assert_eq!(ada.get("/api/posts/1").await.body["title"], "Ada one", "[{}] nothing written", t.name);

        let r = ada
            .delete_json("/api/posts/bulk", json!({ "ids": [1, 2] }))
            .await;
        assert_eq!((r.status, r.body["params"]["id"].clone()), (403, json!(2)), "[{}] {}", t.name, r.text);
        assert_eq!(ada.get("/api/posts/1").await.status, 200, "[{}] nothing deleted", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn can_tells_the_client_what_it_may_do() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&app).await;

        let r = as_user(&app, "1").get("/api/posts").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let can: Vec<_> = r.body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["id"].clone(), row["_can"].clone()))
            .collect();
        assert_eq!(
            can,
            [
                (json!(1), json!({ "update": true, "delete": true })),
                (json!(2), json!({ "update": false, "delete": false })),
                (json!(3), json!({ "update": true, "delete": false })),
            ],
            "[{}]",
            t.name
        );

        let r = app.test_client().get("/api/posts/1").await;
        assert_eq!(r.body["_can"], json!({ "update": false }), "[{}] a visitor: 401 is false", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn the_actor_is_loaded_once_and_can_stop_the_request() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&app).await;

        let r = as_user(&app, "banned").get("/api/posts").await;
        assert_eq!((r.status, r.body["code"].clone()), (403, json!("account.suspended")), "[{}]", t.name);

        let r = as_user(&app, "1")
            .patch("/api/posts/1", json!({ "title": "x" }))
            .await;
        let steps = r.steps();
        assert_eq!(steps.iter().filter(|s| s.starts_with("> actor ")).count(), 1, "{steps:?}");
        assert!(
            steps
                .iter()
                .any(|s| s.starts_with("> authorize ") && s.ends_with("author_or_admin")),
            "{steps:?}"
        );
        t
    })
    .await;
}

#[tokio::test]
async fn recorded_steps_equal_describe() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        seed(&app).await;
        let described = |method: &str, path: &str| {
            app.routes()
                .into_iter()
                .find(|r| r.method == method && r.path == path)
                .map(|r| r.step_labels())
                .unwrap_or_default()
        };
        let without_actor = |steps: Vec<String>| -> Vec<String> {
            steps
                .into_iter()
                .filter(|s| !s.starts_with("> actor "))
                .collect()
        };
        let ada = as_user(&app, "1");
        let r = ada.post("/api/posts", json!({ "title": "New" })).await;
        assert_eq!(without_actor(r.steps()), described("POST", "/api/posts"), "[{}] insert", t.name);
        let r = ada.patch("/api/posts/1", json!({ "title": "x" })).await;
        assert_eq!(without_actor(r.steps()), described("PATCH", "/api/posts/{id}"), "[{}] patch", t.name);
        let r = ada.get("/api/posts/1").await;
        assert_eq!(without_actor(r.steps()), described("GET", "/api/posts/{id}"), "[{}] show", t.name);
        let r = ada.delete("/api/posts/1").await;
        assert_eq!(without_actor(r.steps()), described("DELETE", "/api/posts/{id}"), "[{}] delete", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn check_runs_a_policy_outside_a_request() {
    let row = Record::new()
        .with(posts::ID, 1)
        .with(posts::TITLE, "Ada one")
        .with(posts::USER_ID, 1);
    let db = Db::lazy_for_tests();
    let state = std::sync::Arc::new(());
    let ada = Request::test().with_actor(Me { id: 1, admin: false });
    let bob = Request::test().with_actor(Me { id: 2, admin: false });
    let ok = policy()
        .check(ada, db.clone(), state.clone(), Action::Update, Some(&row), &Record::new())
        .await;
    assert!(ok.is_ok());
    let refused = policy()
        .check(bob, db, state, Action::Update, Some(&row), &Record::new())
        .await;
    let Err(Halt::Api(error)) = refused else { panic!("bob is not the author") };
    assert_eq!((error.status.as_u16(), error.params["action"].clone()), (403, json!("update")));
}

fn build(f: impl FnOnce(&mut Api<()>)) -> Vec<&'static str> {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    f(&mut api);
    let mut codes = api.build().err().map(|e| e.codes()).unwrap_or_default();
    codes.sort_unstable();
    codes
}

#[tokio::test]
async fn build_checks() {
    // E109: a write the policy has no rule for; an upsert, which does not run policies.
    let codes = build(|api| {
        api.actor(load_me);
        api.policy(Policy::<(), Me>::new(&posts::TABLE).update(author_or_admin));
        let r = api.resource("posts", &posts::TABLE);
        r.insert().fillable([posts::TITLE]);
        r.patch().fillable([posts::TITLE]);
        r.upsert()
            .fillable([posts::TITLE])
            .conflict_on([posts::TITLE]);
    });
    assert_eq!(codes, ["KERVAN-E109", "KERVAN-E109"]);

    // `.skip_policy(why)` answers E109.
    let codes = build(|api| {
        api.actor(load_me);
        api.policy(Policy::<(), Me>::new(&posts::TABLE).update(author_or_admin));
        let r = api.resource("posts", &posts::TABLE);
        r.insert()
            .fillable([posts::TITLE])
            .skip_policy("seeded by an admin tool behind its own middleware");
    });
    assert!(codes.is_empty(), "{codes:?}");

    // E110: a column of another table. E111: a column no endpoint writes.
    let codes = build(|api| {
        api.actor(load_me);
        api.policy(
            Policy::<(), Me>::new(&posts::TABLE)
                .update(author_or_admin)
                .write_column(users::NAME, admins_only)
                .write_column(posts::USER_ID, admins_only),
        );
        api.resource("posts", &posts::TABLE)
            .patch()
            .fillable([posts::TITLE]);
    });
    assert_eq!(codes, ["KERVAN-E110", "KERVAN-E111"]);

    // E112: no actor loader; two loaders; a loader of another type.
    async fn load_number(_ctx: ActorCtx<()>) -> ActorResult<i64> {
        Ok(Some(7))
    }
    assert_eq!(
        build(|api| {
            api.policy(Policy::<(), Me>::new(&posts::TABLE).update(author_or_admin));
        }),
        ["KERVAN-E112"]
    );
    assert_eq!(
        build(|api| {
            api.actor(load_me).actor(load_me);
        }),
        ["KERVAN-E112"]
    );
    assert_eq!(
        build(|api| {
            api.actor(load_number);
            api.policy(Policy::<(), Me>::new(&posts::TABLE).update(author_or_admin));
        }),
        ["KERVAN-E112"]
    );
    // A policy with the actor type `()` needs no loader.
    assert!(
        build(|api| {
            api.policy(Policy::<(), ()>::new(&posts::TABLE).update(Policy::allow));
        })
        .is_empty()
    );

    // E113: two policies; `.skip_policy` on a read, on a table without a policy, without a reason.
    let codes = build(|api| {
        api.actor(load_me);
        api.policy(Policy::<(), Me>::new(&posts::TABLE).update(author_or_admin));
        api.policy(Policy::<(), Me>::new(&posts::TABLE).update(author_or_admin));
        let r = api.resource("posts", &posts::TABLE);
        r.show().skip_policy("reads are not guarded");
        r.patch().fillable([posts::TITLE]).skip_policy(" ");
        api.resource("users", &users::TABLE)
            .insert()
            .fillable([users::NAME])
            .skip_policy("no policy here");
    });
    assert_eq!(codes, ["KERVAN-E113", "KERVAN-E113", "KERVAN-E113", "KERVAN-E113"]);

    // E114: `.can(..)` without a policy, or asking an action without rules.
    let codes = build(|api| {
        api.actor(load_me);
        api.policy(Policy::<(), Me>::new(&posts::TABLE).update(author_or_admin));
        api.resource("posts", &posts::TABLE)
            .show()
            .can([Action::Update, Action::Delete]);
        api.resource("users", &users::TABLE)
            .show()
            .can([Action::Update]);
    });
    assert_eq!(codes, ["KERVAN-E114", "KERVAN-E114"]);
}

#[tokio::test]
async fn openapi_shows_the_403_and_can() {
    each_backend(ddl, |t| async move {
        let app = app(&t);
        let doc = app.openapi();
        let patch = &doc["paths"]["/api/posts/{id}"]["patch"];
        assert!(patch["responses"]["403"].is_object(), "{patch}");
        assert!(
            patch["description"]
                .as_str()
                .unwrap_or_default()
                .contains("authorization.denied")
        );
        let show = &doc["paths"]["/api/posts/{id}"]["get"];
        let schema = show["responses"]["200"]["content"]["application/json"]["schema"].to_string();
        assert!(schema.contains("_can"), "{schema}");
        assert!(doc["paths"]["/api/posts/{id}"]["get"]["responses"]["403"].is_null(), "reads are not refused");
        t
    })
    .await;
}
