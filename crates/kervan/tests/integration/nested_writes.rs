//! `insert().nested(..)`: the parent row and its related rows in one request, one transaction.
//! has_one (create or link), has_many (create), through (link). On every backend.

use crate::common::schema::relations::{POST_AUTHOR, POST_COMMENTS};
use crate::common::schema::{comments, ddl, posts, users};
use crate::common::{TestDb, codes, each_backend};
use crate::many_to_many::{STUDENT_COURSES, courses, students};
use kervan::prelude::*;
use kervan::rules::{email, required};
use kervan::testing::TestClient;
use serde_json::json;

fn author() -> Nested<()> {
    Nested::has_one(POST_AUTHOR, View::new(&users::TABLE).hide([users::CREATED_AT, users::UPDATED_AT]))
        .create([users::NAME, users::EMAIL])
        .or_link()
        .validation(Rules::new().field(users::EMAIL, [required(), email()]))
}

fn comments_nested() -> Nested<()> {
    Nested::has_many(POST_COMMENTS, View::raw(&comments::TABLE))
        .create([comments::BODY])
        .validation(Rules::new().field(comments::BODY, [required()]))
        .max_items(2)
}

async fn after(ctx: kervan::AfterInsert<()>) -> HookResult<kervan::AfterInsert<()>> {
    // The hook sees what was written: fail on purpose to prove the rollback.
    if ctx.nested("comments").len() == 2 && ctx.nested("comments")[1].opt_str(comments::BODY)? == Some("boom") {
        return Err(ApiError::bad_request("boom", "Boom.").into());
    }
    Ok(ctx)
}

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    api.resource("posts", &posts::TABLE)
        .insert()
        .fillable([posts::TITLE, posts::USER_ID])
        .reject_unknown() // the relation names are not refused
        .nested(author())
        .nested(comments_nested())
        .after_insert(after);
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn has_one_and_has_many_are_written_with_the_row() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post(
                "/api/posts",
                json!({
                    "title": "Hello",
                    "author": { "name": "Ada", "email": "ada@x.io" },
                    "comments": [{ "body": "first" }, { "body": "second" }],
                }),
            )
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let user_id = r.body["author"]["id"].clone();
        assert_eq!(r.body["user_id"], user_id, "[{}] the foreign key is the new row's key", t.name);
        assert_eq!(r.body["author"], json!({ "id": user_id, "name": "Ada", "email": "ada@x.io", "age": null }));
        assert_eq!(r.body["comments"][1]["body"], "second");
        assert_eq!(r.body["comments"][0]["post_id"], r.body["id"]);
        assert_eq!((t.count("users").await, t.count("comments").await), (1, 2));

        // Link the existing author instead.
        let r = client
            .post("/api/posts", json!({ "title": "Again", "author": { "id": user_id } }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["user_id"], user_id);
        assert_eq!(r.body["author"]["name"], "Ada");
        assert_eq!(t.count("users").await, 1);

        // Nothing sent: nothing written, no key in the response.
        let r = client.post("/api/posts", json!({ "title": "Plain" })).await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert!(r.body.get("author").is_none() && r.body.get("comments").is_none());
        t
    })
    .await;
}

#[tokio::test]
async fn every_error_comes_back_at_once_under_its_full_path() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post(
                "/api/posts",
                json!({
                    "author": { "name": "Ada", "email": "nope", "role": "admin" },
                    "comments": [{ "body": "ok" }, { "body": "", "post_id": 9 }],
                }),
            )
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(
            codes(&r.body),
            json!({
                "author.role": ["not_allowed"],
                "comments.1.post_id": ["not_allowed"],
            }),
            "[{}] unknown keys first: the row is not built",
            t.name
        );

        let r = client
            .post(
                "/api/posts",
                json!({ "author": { "name": "Ada", "email": "nope" }, "comments": [{ "body": "ok" }, { "body": "" }] }),
            )
            .await;
        let found = codes(&r.body);
        assert_eq!(found["author.email"], json!(["email"]), "[{}] {}", t.name, r.text);
        assert_eq!(found["comments.1.body"], json!(["required"]), "[{}] {}", t.name, r.text);

        let r = client
            .post(
                "/api/posts",
                json!({ "title": "x", "comments": [{ "body": "a" }, { "body": "b" }, { "body": "c" }] }),
            )
            .await;
        assert_eq!(codes(&r.body), json!({ "comments": ["max.items"] }), "[{}] {}", t.name, r.text);

        let r = client
            .post("/api/posts", json!({ "title": "x", "author": "Ada", "comments": {} }))
            .await;
        assert_eq!(codes(&r.body), json!({ "author": ["object"], "comments": ["array"] }), "[{}] {}", t.name, r.text);

        let r = client
            .post("/api/posts", json!({ "title": "x", "author": { "id": 404 } }))
            .await;
        assert_eq!(codes(&r.body), json!({ "author.id": ["reference"] }), "[{}] {}", t.name, r.text);

        let r = client
            .post("/api/posts", json!({ "title": "x", "user_id": 1, "author": { "id": 1 } }))
            .await;
        assert_eq!(codes(&r.body), json!({ "user_id": ["prohibited"] }), "[{}] both ways at once", t.name);

        assert_eq!((t.count("posts").await, t.count("users").await, t.count("comments").await), (0, 0, 0));
        t
    })
    .await;
}

#[tokio::test]
async fn a_failure_after_the_writes_rolls_everything_back() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post(
                "/api/posts",
                json!({ "title": "x", "author": { "name": "Ada", "email": "a@x.io" }, "comments": [{ "body": "a" }, { "body": "boom" }] }),
            )
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!((t.count("posts").await, t.count("users").await, t.count("comments").await), (0, 0, 0));
        t
    })
    .await;
}

async fn no_new_users(_ctx: PolicyCtx<(), ()>) -> PolicyResult {
    Err(Deny::because("users.closed").into())
}

#[tokio::test]
async fn the_related_tables_policy_runs_even_when_the_endpoint_skips_its_own() {
    each_backend(ddl, |t| async move {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.policy(Policy::<(), ()>::new(&users::TABLE).create(no_new_users));
        api.policy(Policy::<(), ()>::new(&posts::TABLE).create(no_new_users));
        api.resource("posts", &posts::TABLE)
            .insert()
            .skip_policy("the test: only the users policy matters")
            .fillable([posts::TITLE])
            .nested(author());
        let client = api.build().expect("build").test_client();
        let r = client
            .post("/api/posts", json!({ "title": "x", "author": { "name": "Ada", "email": "a@x.io" } }))
            .await;
        assert_eq!(r.status, 403, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "authorization.denied", "[{}] {}", t.name, r.text);
        t.exec("INSERT INTO users (id, email, name) VALUES (7, 'b@x.io', 'Bo')")
            .await;
        let r = client
            .post("/api/posts", json!({ "title": "x", "author": { "id": 7 } }))
            .await;
        assert_eq!(r.status, 201, "[{}] linking creates no user: {}", t.name, r.text);
        assert_eq!(t.count("posts").await, 1);
        t
    })
    .await;
}

#[tokio::test]
async fn through_links_visible_rows_only() {
    each_backend(crate::many_to_many::ddl, |t| async move {
        crate::many_to_many::seed(&t).await;
        if t.is_postgres() {
            // The seed sets ids by hand; move the sequences past them.
            t.exec("SELECT setval('students_id_seq', 100); SELECT setval('enrollments_id_seq', 100)")
                .await;
        }
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.resource("courses", &courses::TABLE)
            .soft_delete(courses::DELETED_AT);
        api.resource("students", &students::TABLE)
            .insert()
            .fillable([students::NAME])
            .nested(
                Nested::through(STUDENT_COURSES, View::raw(&courses::TABLE))
                    .link()
                    .max_items(3),
            );
        let client = api.build().expect("build").test_client();

        let r = client
            .post("/api/students", json!({ "name": "Deniz", "courses": [10, 12, 10] }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let titles: Vec<&str> = r.body["courses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["title"].as_str())
            .collect();
        assert_eq!(titles, ["Math", "Chemistry"], "[{}] duplicates are linked once", t.name);
        assert_eq!(t.count("enrollments").await, 6);

        // Biology (13) is soft-deleted, 99 does not exist.
        let r = client
            .post("/api/students", json!({ "name": "Ece", "courses": [13] }))
            .await;
        assert_eq!(codes(&r.body), json!({ "courses": ["reference"] }), "[{}] {}", t.name, r.text);
        let r = client
            .post("/api/students", json!({ "name": "Ece", "courses": [10, "x", 99, 11] }))
            .await;
        assert_eq!(codes(&r.body)["courses"], json!(["max.items"]), "[{}] {}", t.name, r.text);
        assert_eq!(t.count("students").await, 4);
        t
    })
    .await;
}

#[tokio::test]
async fn build_checks() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let posts_r = api.resource("posts", &posts::TABLE);
    posts_r
        .insert()
        .fillable([posts::TITLE])
        // E121: has_many relation written as has_one; E121: relation of another table.
        .nested(Nested::has_one(POST_COMMENTS, View::raw(&comments::TABLE)).create([comments::BODY]))
        .nested(
            Nested::has_many(crate::common::schema::relations::USER_POSTS, View::raw(&posts::TABLE))
                .create([posts::TITLE]),
        );
    let users_r = api.resource("users", &users::TABLE);
    users_r.insert().fillable([users::NAME]).nested(
        // E122: no max_items; E124: the foreign key in create.
        Nested::has_many(crate::common::schema::relations::USER_POSTS, View::raw(&posts::TABLE))
            .create([posts::TITLE, posts::USER_ID]),
    );
    let errors = api.build().err().expect("fails");
    let mut found = errors.codes();
    found.sort();
    assert_eq!(found, ["KERVAN-E121", "KERVAN-E121", "KERVAN-E122", "KERVAN-E124"], "{errors}");
}

async fn allow(_ctx: PolicyCtx<(), ()>) -> PolicyResult {
    Ok(())
}

#[tokio::test]
async fn recorded_steps_equal_explain() {
    each_backend(ddl, |t| async move {
        let config = AppConfig { steps_header: true, ..AppConfig::default() };
        let mut api = Api::new(config, t.db.clone(), ());
        api.prefix("/api");
        api.policy(Policy::<(), ()>::new(&posts::TABLE).create(allow));
        api.policy(Policy::<(), ()>::new(&users::TABLE).create(allow));
        api.resource("posts", &posts::TABLE)
            .insert()
            .fillable([posts::TITLE])
            .nested(author())
            .nested(comments_nested());
        let app = api.build().expect("build");
        let client = app.test_client();
        let r = client
            .post(
                "/api/posts",
                json!({ "title": "x", "author": { "name": "Ada", "email": "a@x.io" }, "comments": [{ "body": "a" }] }),
            )
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let route = app
            .routes()
            .into_iter()
            .find(|r| r.method == "POST" && r.path == "/api/posts");
        let described = route.as_ref().map(|r| r.step_labels()).unwrap_or_default();
        assert_eq!(r.steps(), described, "[{}]", t.name);
        if let Some(route) = route {
            eprintln!("{}", route.explain());
        }
        t
    })
    .await;
}
