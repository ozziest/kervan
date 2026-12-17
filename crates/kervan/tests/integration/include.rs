//! `?with=`: related rows in the response (has_one, has_many, nested, fields). On both backends.

use crate::common::schema::relations::{POST_AUTHOR, POST_COMMENTS, USER_POSTS};
use crate::common::schema::{comments, ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::RequestCtx;
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

fn mark(mut record: Record, _req: &Request) -> Result<Record, Halt> {
    record.set_extra("v", 1);
    Ok(record)
}

fn author() -> Include {
    Include::new(POST_AUTHOR, View::new(&users::TABLE).hide([users::EMAIL])).fields([users::ID, users::NAME])
}

fn post_comments() -> Include {
    Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
        .order_by([desc(comments::ID)])
        .unlimited("test posts have a few comments")
}

fn app(t: &TestDb) -> (kervan::BuiltApp<()>, TestClient) {
    let posts_resource = |api: &mut Api<_>| {
        let resource = api.resource("posts", &posts::TABLE);
        resource.soft_delete(posts::DELETED_AT);
        resource.insert().fillable([posts::TITLE, posts::USER_ID]);
        resource.delete();
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .include_spec(author())
            .include_spec(post_comments());
        resource.list_all();
        resource.show().include_spec(author());
    };
    let users_resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource.insert().fillable([users::EMAIL, users::NAME]);
        resource.show().include_spec(
            Include::new(USER_POSTS, View::raw(&posts::TABLE))
                .soft_delete(posts::DELETED_AT)
                .unlimited("test users have a few posts")
                .include(Include::new(POST_COMMENTS, View::raw(&comments::TABLE)).unlimited("a few comments")),
        );
    };
    let comments_resource = |api: &mut Api<_>| {
        let resource = api.resource("comments", &comments::TABLE);
        resource
            .insert()
            .fillable([comments::POST_ID, comments::BODY]);
    };
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let app = {
        let mut api = Api::new(config, t.db.clone(), ());
        api.prefix("/api");
        api.map_records(mark);
        (posts_resource)(&mut api);
        (users_resource)(&mut api);
        (comments_resource)(&mut api);
        api.build().expect("build")
    };
    let client = app.test_client();
    (app, client)
}

/// Ada (1) wrote posts 1 and 2; post 3 has no author. Post 1 has comments 1 and 2.
async fn seed(client: &TestClient) {
    client
        .post("/api/users", json!({ "email": "ada@x.io", "name": "Ada" }))
        .await;
    for (title, user) in [("one", Some(1)), ("two", Some(1)), ("orphan", None)] {
        client
            .post("/api/posts", json!({ "title": title, "user_id": user }))
            .await;
    }
    for body in ["first", "second"] {
        client
            .post("/api/comments", json!({ "post_id": 1, "body": body }))
            .await;
    }
}

#[tokio::test]
async fn has_one_and_has_many_come_under_the_relation_name() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        seed(&client).await;

        let r = client.get("/api/posts?with=author,comments").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let data = &r.body["data"];
        assert_eq!(
            data[0]["author"],
            json!({ "id": 1, "name": "Ada", "age": null, "created_at": null, "updated_at": null, "v": 1 })
        );
        assert_eq!(data[2]["author"], json!(null), "[{}] no author", t.name);
        let bodies: Vec<&str> = data[0]["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["body"].as_str())
            .collect();
        assert_eq!(bodies, ["second", "first"], "[{}] order_by desc", t.name);
        assert_eq!(data[1]["comments"], json!([]), "[{}] none", t.name);

        let plain = client.get("/api/posts").await;
        assert_eq!(plain.body["data"][0].get("author"), None, "nothing unless asked");
        t
    })
    .await;
}

#[tokio::test]
async fn fields_and_nesting() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        seed(&client).await;

        let r = client.get("/api/posts/1?with=author{name}").await;
        assert_eq!(r.body["author"], json!({ "name": "Ada", "v": 1 }), "[{}] {}", t.name, r.text);

        assert_eq!(client.delete("/api/posts/2").await.status, 204);
        let r = client.get("/api/users/1?with=posts{comments}").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let posts = r.body["posts"].as_array().cloned().unwrap_or_default();
        assert_eq!(posts.len(), 1, "[{}] the soft-deleted post is not included", t.name);
        assert_eq!(posts[0]["comments"].as_array().map(Vec::len), Some(2));
        t
    })
    .await;
}

#[tokio::test]
async fn has_many_limit_takes_the_first_rows_of_each_parent_in_one_query() {
    each_backend(ddl, |t| async move {
        let app = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api");
            let resource = api.resource("posts", &posts::TABLE);
            resource.insert().fillable([posts::TITLE]);
            resource
                .paginate(PerPage { default: 10, min: 10, max: 10 })
                .include_spec(
                    Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
                        .order_by([desc(comments::ID)])
                        .limit(2),
                );
            resource
                .show()
                .include_spec(Include::new(POST_COMMENTS, View::raw(&comments::TABLE)).limit(1));
            api.resource("comments", &comments::TABLE)
                .insert()
                .fillable([comments::POST_ID, comments::BODY]);
            api.build().expect("build")
        };
        let client = app.test_client();
        for title in ["one", "two", "three"] {
            client.post("/api/posts", json!({ "title": title })).await;
        }
        for (post, body) in [(1, "a"), (2, "b"), (1, "c"), (1, "d"), (2, "e")] {
            client
                .post("/api/comments", json!({ "post_id": post, "body": body }))
                .await;
        }
        let bodies = |value: &serde_json::Value| -> Vec<String> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["body"].as_str().map(str::to_string))
                .collect()
        };

        let r = client.get("/api/posts?with=comments").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let data = &r.body["data"];
        assert_eq!(bodies(&data[0]["comments"]), ["d", "c"], "[{}] the newest two", t.name);
        assert_eq!(bodies(&data[1]["comments"]), ["e", "b"], "[{}] each parent its own two", t.name);
        assert_eq!(data[2]["comments"], json!([]), "[{}] none", t.name);

        let r = client.get("/api/posts/1?with=comments").await;
        assert_eq!(bodies(&r.body["comments"]), ["a"], "[{}] primary key ascending by default", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn where_eq_narrows_the_related_rows() {
    each_backend(ddl, |t| async move {
        let app = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api");
            let resource = api.resource("posts", &posts::TABLE);
            resource.insert().fillable([posts::TITLE, posts::USER_ID]);
            resource
                .show()
                .include_spec(
                    Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
                        .where_eq(comments::BODY, "keep")
                        .unlimited("a few comments"),
                )
                .include_spec(Include::new(POST_AUTHOR, View::raw(&users::TABLE)).where_eq(users::NAME, "Bob"));
            api.resource("users", &users::TABLE)
                .insert()
                .fillable([users::EMAIL, users::NAME]);
            api.resource("comments", &comments::TABLE)
                .insert()
                .fillable([comments::POST_ID, comments::BODY]);
            api.build().expect("build")
        };
        let client = app.test_client();
        client
            .post("/api/users", json!({ "email": "ada@x.io", "name": "Ada" }))
            .await;
        client
            .post("/api/posts", json!({ "title": "one", "user_id": 1 }))
            .await;
        for body in ["keep", "drop", "keep"] {
            client
                .post("/api/comments", json!({ "post_id": 1, "body": body }))
                .await;
        }

        let r = client.get("/api/posts/1?with=comments,author").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let ids: Vec<i64> = r.body["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["id"].as_i64())
            .collect();
        assert_eq!(ids, [1, 3], "[{}] only the matching comments", t.name);
        assert_eq!(r.body["author"], json!(null), "[{}] has_one that does not match is null", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn bad_with_is_400() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let e = |path: &'static str| {
            let client = &client;
            async move {
                let r = client.get(path).await;
                assert_eq!(r.status, 400, "{path}: {}", r.text);
                format!("{} {}", r.body["code"].as_str().unwrap_or_default(), r.body["params"])
            }
        };
        assert_eq!(e("/api/posts?with=nope").await, "include.unknown {}");
        assert_eq!(
            e("/api/posts?with=author{email}").await,
            r#"include.field_not_allowed {"field":"email","relation":"author"}"#
        );
        assert_eq!(e("/api/posts?with=author{nope}").await, r#"include.unknown {"relation":"author"}"#);
        assert_eq!(
            e("/api/posts?with=comments{body}").await,
            r#"include.field_not_allowed {"field":"body","relation":"comments"}"#
        );
        assert_eq!(e("/api/posts?with=author,author").await, r#"include.duplicate {"relation":"author"}"#);
        assert_eq!(e("/api/posts?with=author{name").await, "include.syntax {}");
        assert_eq!(e("/api/posts/all?with=author").await, r#"query.not_enabled {"param":"with"}"#);
        t
    })
    .await;
}

#[tokio::test]
async fn explain_lists_the_includes() {
    each_backend(ddl, |t| async move {
        let (app, client) = app(&t);
        seed(&client).await;
        let route = app.routes().into_iter().find(|r| r.method == "GET" && r.path == "/api/posts").expect("route");
        let step = route.steps.iter().find(|s| s.label == "include.load").map(|s| s.detail.clone()).unwrap_or_default();
        assert_eq!(
            step,
            "one IN (..) query per requested relation: author (posts.user_id → users.id) fields: id, name [hide: email · app map: integration::include::mark · picked fields] · comments (posts.id ← comments.post_id) unlimited (test posts have a few comments) [app map: integration::include::mark]"
        );
        let r = client.get("/api/posts?with=author").await;
        assert_eq!(r.steps(), route.step_labels(), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_includes_that_do_not_fit() {
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        let resource = api.resource("posts", &posts::TABLE);
        resource
            .show()
            .include(USER_POSTS, View::raw(&posts::TABLE)) // KERVAN-E020: starts at users
            .include(POST_AUTHOR, View::raw(&posts::TABLE)) // KERVAN-E021: view of posts
            .include_spec(
                Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
                    .fields([users::NAME]) // KERVAN-E010
                    .unlimited("a few"),
            )
            .include(POST_COMMENTS, View::raw(&comments::TABLE)); // KERVAN-E020: twice, KERVAN-E054: no limit
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .include_spec(Include::new(POST_COMMENTS, View::raw(&comments::TABLE)).limit(0)) // KERVAN-E054
            .include_spec(Include::new(POST_AUTHOR, View::raw(&users::TABLE)).limit(5)); // KERVAN-E054: has_one
        resource
            .list_all()
            .include_spec(
                Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
                    .limit(5)
                    .unlimited("x"), // KERVAN-E054
            )
            .include_spec(
                Include::new(POST_AUTHOR, View::raw(&users::TABLE))
                    .where_eq(comments::BODY, "x") // KERVAN-E053: another table
                    .where_eq(users::ID, "not a number"), // KERVAN-E053: wrong type
            );
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(
        codes,
        [
            "KERVAN-E010",
            "KERVAN-E020",
            "KERVAN-E020",
            "KERVAN-E021",
            "KERVAN-E053",
            "KERVAN-E053",
            "KERVAN-E054",
            "KERVAN-E054",
            "KERVAN-E054",
            "KERVAN-E054"
        ],
        "{errors}"
    );
}

#[derive(Clone)]
struct Viewer {
    body: String,
}

static HOOK_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

async fn viewer_from_token(mut ctx: RequestCtx<()>) -> HookResult<RequestCtx<()>> {
    if let Some(token) = ctx.req.bearer_token().map(str::to_string) {
        ctx.req.insert_extension(Viewer { body: token });
    }
    Ok(ctx)
}

async fn visible_comments(mut ctx: IncludeQuery) -> HookResult<IncludeQuery> {
    HOOK_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let viewer = ctx
        .req
        .extension::<Viewer>()
        .cloned()
        .ok_or_else(|| Halt::from(ApiError::unauthorized("auth.required", "Login required")))?;
    assert_eq!(ctx.include, "comments");
    ctx.query.where_eq(comments::BODY, viewer.body)?;
    Ok(ctx)
}

async fn orders_the_rows(mut ctx: IncludeQuery) -> HookResult<IncludeQuery> {
    ctx.query.order_by(comments::ID, Order::Desc)?;
    Ok(ctx)
}

#[tokio::test]
async fn before_query_narrows_with_the_session_once_per_request() {
    each_backend(ddl, |t| async move {
        let app = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api");
            let resource = api.resource("posts", &posts::TABLE);
            resource.middleware(viewer_from_token);
            resource.insert().fillable([posts::TITLE]);
            resource
                .paginate(PerPage { default: 10, min: 10, max: 10 })
                .include_spec(
                    Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
                        .before_query(visible_comments)
                        .unlimited("a few comments"),
                );
            resource.show().include_spec(
                Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
                    .before_query(orders_the_rows)
                    .unlimited("a few comments"),
            );
            api.resource("comments", &comments::TABLE)
                .insert()
                .fillable([comments::POST_ID, comments::BODY]);
            api.build().expect("build")
        };
        let client = app.test_client();
        for title in ["one", "two"] {
            client.post("/api/posts", json!({ "title": title })).await;
        }
        for (post, body) in [(1, "ada"), (1, "bob"), (2, "ada"), (2, "ada")] {
            client
                .post("/api/comments", json!({ "post_id": post, "body": body }))
                .await;
        }

        HOOK_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
        let r = client
            .with_header("authorization", "Bearer ada")
            .get("/api/posts?with=comments")
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let counts: Vec<usize> = r.body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p["comments"].as_array().map_or(0, Vec::len))
            .collect();
        assert_eq!(counts, [1, 2], "[{}] only ada's comments", t.name);
        assert_eq!(HOOK_CALLS.load(std::sync::atomic::Ordering::SeqCst), 1, "[{}] once per request", t.name);

        client.get("/api/posts").await;
        assert_eq!(HOOK_CALLS.load(std::sync::atomic::Ordering::SeqCst), 1, "[{}] not without ?with", t.name);

        let r = client.get("/api/posts?with=comments").await;
        assert_eq!(r.status, 401, "[{}] the hook's error is the response: {}", t.name, r.text);

        let r = client.get("/api/posts/1?with=comments").await;
        assert_eq!(r.status, 500, "[{}] a hook may not order the rows: {}", t.name, r.text);

        let route = app
            .routes()
            .into_iter()
            .find(|r| r.method == "GET" && r.path == "/api/posts")
            .expect("route");
        let step = route
            .steps
            .iter()
            .find(|s| s.label == "include.load")
            .map(|s| s.detail.clone())
            .unwrap_or_default();
        assert!(step.contains("before_query"), "{step}");
        assert!(step.contains("visible_comments"), "{step}");
        t
    })
    .await;
}
