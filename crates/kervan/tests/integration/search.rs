//! Search: `SearchIndex` + `.sync_search(..)` + `.search(..)`, with `MemoryEngine` on every
//! backend. The engine only finds ids; the database decides what is returned.

use std::sync::Arc;

use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::search::{MemoryEngine, SearchEngine};
use kervan::{BuiltApp, HookResult};
use serde_json::{Value, json};

const INDEX: SearchIndex = SearchIndex::new("posts", &posts::TABLE)
    .fields(&[posts::TITLE])
    .keys(&[posts::USER_ID])
    .soft_delete(posts::DELETED_AT);

const PAGE: PerPage = PerPage { default: 10, min: 1, max: 50 };

async fn fail_after(ctx: kervan::AfterInsert<()>) -> HookResult<kervan::AfterInsert<()>> {
    if ctx.item.get_named("title") == Some(&json!("rolled back")) {
        return Err(ApiError::bad_request("test.no", "no").into());
    }
    Ok(ctx)
}

fn app(t: &TestDb, engine: Arc<MemoryEngine>) -> BuiltApp<()> {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api").search_engine_shared(engine);
    api.resource("users", &users::TABLE)
        .insert()
        .fillable([users::EMAIL, users::NAME]);
    let posts = api.resource("posts", &posts::TABLE);
    posts.soft_delete(posts::DELETED_AT);
    posts
        .insert()
        .fillable([posts::TITLE, posts::USER_ID])
        .transaction()
        .after_insert(fail_after)
        .sync_search(&INDEX);
    posts.patch().fillable([posts::TITLE]).sync_search(&INDEX);
    posts.delete().sync_search(&INDEX);
    posts.force_delete().sync_search(&INDEX);
    posts
        .search(&INDEX, PAGE)
        .fields([posts::ID, posts::TITLE])
        .filter(posts::USER_ID, Ops::COMPARE)
        .filter(posts::USER_ID, Ops::NULLS)
        .highlight([posts::TITLE]);
    let nested = api.resource("posts", &posts::TABLE);
    nested.soft_delete(posts::DELETED_AT).under(
        Parent::new("users", users::ID)
            .param("user_id")
            .link(posts::USER_ID),
    );
    nested.search(&INDEX, PAGE);
    api.build().expect("build")
}

fn titles(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r["title"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

async fn seed(app: &BuiltApp<()>) {
    let client = app.test_client();
    for (email, name) in [("ada@example.com", "Ada"), ("bob@example.com", "Bob")] {
        let r = client
            .post("/api/users", json!({ "email": email, "name": name }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    for (title, user) in [("Async Rust in practice", 1), ("Rust macros", 2), ("Gardening notes", 1)] {
        let r = client
            .post("/api/posts", json!({ "title": title, "user_id": user }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    app.search_settled().await;
}

#[tokio::test]
async fn writes_keep_the_index_in_step() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let app = app(&t, engine.clone());
        seed(&app).await;
        let client = app.test_client();

        let found = client.get("/api/posts/search?text=rust").await;
        assert_eq!(found.status, 200, "[{}] {}", t.name, found.text);
        assert_eq!(titles(&found.body).len(), 2, "[{}] {}", t.name, found.text);
        assert_eq!(found.body["pagination"]["total"], 2, "[{}]", t.name);
        let typo = client.get("/api/posts/search?text=gardning").await;
        assert_eq!(titles(&typo.body), ["Gardening notes"], "[{}] one typo matches", t.name);

        // The document holds the primary key, fields and keys only.
        let doc = engine.document(&INDEX, &json!(1)).expect("indexed");
        assert_eq!(doc.values.keys().collect::<Vec<_>>(), ["title", "user_id"], "[{}]", t.name);

        let r = client
            .patch("/api/posts/3", json!({ "title": "Compost basics" }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        app.search_settled().await;
        assert!(titles(&client.get("/api/posts/search?text=gardening").await.body).is_empty(), "[{}]", t.name);
        assert_eq!(titles(&client.get("/api/posts/search?text=compost").await.body), ["Compost basics"]);

        assert_eq!(client.delete("/api/posts/2").await.status, 204, "[{}] soft delete", t.name);
        app.search_settled().await;
        assert_eq!(titles(&client.get("/api/posts/search?text=rust").await.body), ["Async Rust in practice"]);
        assert_eq!(engine.ids(&INDEX), [json!(1), json!(3)], "[{}] the soft-deleted row left the index", t.name);

        assert_eq!(client.delete("/api/posts/1/force").await.status, 204, "[{}]", t.name);
        app.search_settled().await;
        assert_eq!(engine.ids(&INDEX), [json!(3)], "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn nested_search_and_the_database_has_the_last_word() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let app = app(&t, engine.clone());
        seed(&app).await;
        let client = app.test_client();

        let ada = client.get("/api/users/1/posts/search?text=rust").await;
        assert_eq!(ada.status, 200, "[{}] {}", t.name, ada.text);
        assert_eq!(titles(&ada.body), ["Async Rust in practice"], "[{}]", t.name);
        assert_eq!(
            client
                .get("/api/users/9/posts/search?text=rust")
                .await
                .status,
            404,
            "[{}]",
            t.name
        );

        // A stale document (the row was changed behind Kervan's back) never shows a wrong row:
        // the index says user 1 owns post 2, the database says user 2.
        let mut stale = engine.document(&INDEX, &json!(2)).expect("indexed");
        stale.values.insert("user_id".into(), json!(1));
        engine.upsert(&INDEX, &[stale]).await.expect("upsert");
        let ada = client.get("/api/users/1/posts/search?text=rust").await;
        assert_eq!(titles(&ada.body), ["Async Rust in practice"], "[{}] post 2 dropped", t.name);

        // Soft-deleted in the database, still in the index: not returned.
        t.exec("UPDATE posts SET deleted_at = CURRENT_TIMESTAMP WHERE id = 1")
            .await;
        let all = client.get("/api/posts/search?text=rust").await;
        assert_eq!(titles(&all.body), ["Rust macros"], "[{}]", t.name);

        // `fields` works as on paginate; `sort` does not exist here.
        let picked = client.get("/api/posts/search?text=rust&fields=title").await;
        assert_eq!(picked.body["data"][0]["title"], "Rust macros", "[{}]", t.name);
        assert_eq!(picked.body["data"][0].as_object().map(|o| o.len()), Some(2), "[{}] title and _highlight", t.name);
        assert_eq!(
            client
                .get("/api/posts/search?text=rust&sort=title")
                .await
                .status,
            400
        );
        assert_eq!(client.get("/api/posts/search?text=rust&q={}").await.status, 400);
        t
    })
    .await;
}

#[tokio::test]
async fn highlight_marks_the_words_in_the_returned_value() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let app = app(&t, engine.clone());
        seed(&app).await;
        let client = app.test_client();

        let r = client.get("/api/posts/search?text=asnyc").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(
            r.body["data"][0]["_highlight"],
            json!({ "title": [[
                { "text": "Async", "match": true },
                { "text": " Rust in practice" },
            ]] }),
            "[{}] a typo still marks the word",
            t.name
        );
        // The text marked is the database's, not the index's: a stale document shows nothing old.
        t.exec("UPDATE posts SET title = 'Async Go' WHERE id = 1")
            .await;
        let r = client.get("/api/posts/search?text=rust").await;
        let first = &r.body["data"][0];
        assert_eq!(first["title"], "Async Go", "[{}] {}", t.name, r.text);
        assert_eq!(first["_highlight"], json!({}), "[{}] no match in the shown value, no fragment", t.name);
        // `?fields=` without the title: nothing to highlight.
        let r = client.get("/api/posts/search?text=macros&fields=id").await;
        assert_eq!(r.body["data"][0], json!({ "id": 2, "_highlight": {} }), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn q_filters_on_keys_in_the_engine_and_the_database() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let app = app(&t, engine.clone());
        seed(&app).await;
        let client = app.test_client();
        let search = |filter: &str| format!("/api/posts/search?text=rust&q={}", crate::query::urlencode(filter));

        let bob = client.get(&search(r#"{"user_id.$gt":1}"#)).await;
        assert_eq!(bob.status, 200, "[{}] {}", t.name, bob.text);
        assert_eq!(titles(&bob.body), ["Rust macros"], "[{}]", t.name);
        assert_eq!(bob.body["pagination"]["total"], 1, "[{}] the engine filtered too", t.name);
        let either = client
            .get(&search(r#"{"user_id":1,"$or.user_id":2}"#))
            .await;
        assert_eq!(either.body["pagination"]["total"], 2, "[{}] {}", t.name, either.text);
        let none = client.get(&search(r#"{"user_id":null}"#)).await;
        assert_eq!(none.body["pagination"]["total"], 0, "[{}] {}", t.name, none.text);

        // Not opened: 400, as on paginate.
        assert_eq!(client.get(&search(r#"{"title":"x"}"#)).await.status, 400, "[{}]", t.name);
        assert_eq!(client.get(&search(r#"{"user_id.$in":[1]}"#)).await.status, 400, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn rollback_sends_nothing_and_a_down_engine_only_breaks_search() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let app = app(&t, engine.clone());
        seed(&app).await;
        let client = app.test_client();

        let r = client
            .post("/api/posts", json!({ "title": "rolled back", "user_id": 1 }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        app.search_settled().await;
        assert_eq!(engine.ids(&INDEX).len(), 3, "[{}] nothing sent", t.name);

        engine.set_available(false);
        let r = client
            .post("/api/posts", json!({ "title": "Written anyway", "user_id": 1 }))
            .await;
        assert_eq!(r.status, 201, "[{}] the write does not wait for the engine", t.name);
        let down = client.get("/api/posts/search?text=rust").await;
        assert_eq!(down.status, 503, "[{}] {}", t.name, down.text);
        assert_eq!(down.body["code"], "search.unavailable");
        assert!(!down.text.contains("MemoryEngine"), "the reason stays in the log");
        t
    })
    .await;
}

#[tokio::test]
async fn the_text_is_checked_and_never_a_query_language() {
    each_backend(ddl, |t| async move {
        let app = app(&t, Arc::new(MemoryEngine::new()));
        seed(&app).await;
        let client = app.test_client();
        for (query, status) in [
            ("", 400),
            ("?text=", 400),
            ("?text=%20%20", 400),
            ("?text=*", 200),
            ("?text=title:rust", 200),
            ("?text=%2F.*%2F", 200),
            ("?text=rust%20OR%20garden", 200),
            ("?text=rust&page=1001", 400),
        ] {
            let r = client.get(&format!("/api/posts/search{query}")).await;
            assert_eq!(r.status, status, "[{}] {query}: {}", t.name, r.text);
        }
        let long = "a".repeat(201);
        let r = client.get(&format!("/api/posts/search?text={long}")).await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        // `title:rust` is the two words `title` and `rust`, not a field query: no post has "title".
        let words = client.get("/api/posts/search?text=title:rust").await;
        assert_eq!(words.body["pagination"]["total"], 0, "[{}] {}", t.name, words.text);
        let punctuation = client.get("/api/posts/search?text=rust!").await;
        assert_eq!(titles(&punctuation.body).len(), 2, "[{}] {}", t.name, punctuation.text);
        t
    })
    .await;
}

#[tokio::test]
async fn reindex_rebuilds_from_the_database() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let app = app(&t, engine.clone());
        app.ensure_search_indexes().await.expect("create");
        t.exec("INSERT INTO users (email, name) VALUES ('ada@example.com', 'Ada')")
            .await;
        t.exec("INSERT INTO posts (title, user_id) VALUES ('Written behind the back', 1)")
            .await;
        t.exec("INSERT INTO posts (title, user_id, deleted_at) VALUES ('Deleted one', 1, CURRENT_TIMESTAMP)")
            .await;
        assert!(engine.ids(&INDEX).is_empty());

        let written = app.reindex_search("posts").await.expect("reindex");
        assert_eq!(written, 1, "[{}] soft-deleted rows left out", t.name);
        assert_eq!(engine.ids(&INDEX), [json!(1)], "[{}]", t.name);
        assert!(app.check_search_indexes().await.expect("check").is_empty());
        assert!(app.reindex_search("nope").await.is_err());
        t
    })
    .await;
}

type AfterPatch = kervan::AfterUpdate<()>;

async fn touch_other(ctx: AfterPatch) -> HookResult<AfterPatch> {
    // A hook that changes another indexed row says so itself.
    ctx.db
        .raw_execute("UPDATE posts SET title = 'Retitled by a hook' WHERE id = 2", Vec::<Value>::new())
        .await?;
    ctx.db.sync_search(&INDEX, 2);
    Ok(ctx)
}

#[tokio::test]
async fn hooks_sync_by_hand_after_the_commit() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api").search_engine_shared(engine.clone());
        let posts = api.resource("posts", &posts::TABLE);
        posts.soft_delete(posts::DELETED_AT);
        posts.insert().fillable([posts::TITLE]).sync_search(&INDEX);
        posts
            .patch()
            .fillable([posts::TITLE])
            .transaction()
            .after_patch(touch_other)
            .sync_search(&INDEX);
        let app = api.build().expect("build");
        let client = app.test_client();
        client.post("/api/posts", json!({ "title": "One" })).await;
        client.post("/api/posts", json!({ "title": "Two" })).await;
        let r = client
            .patch("/api/posts/1", json!({ "title": "Uno" }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        app.search_settled().await;
        let doc = engine.document(&INDEX, &json!(2)).expect("indexed");
        assert_eq!(doc.values["title"], "Retitled by a hook", "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_errors_e045_to_e052() {
    fn errors(f: impl FnOnce(&mut Api<()>)) -> String {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        f(&mut api);
        api.build().err().map(|e| e.to_string()).unwrap_or_default()
    }
    let no_engine = errors(|api| {
        api.resource("posts", &posts::TABLE).search(&INDEX, PAGE);
    });
    assert!(no_engine.contains("KERVAN-E045"), "{no_engine}");

    let unsynced = errors(|api| {
        api.search_engine(MemoryEngine::new());
        let posts = api.resource("posts", &posts::TABLE);
        posts.soft_delete(posts::DELETED_AT);
        posts.search(&INDEX, PAGE);
        posts.insert().fillable([posts::TITLE]);
        posts
            .patch()
            .fillable([posts::TITLE])
            .skip_search_sync("titles are fixed by an admin job");
    });
    assert!(unsynced.contains("KERVAN-E046") && unsynced.contains("POST /posts"), "{unsynced}");
    assert!(!unsynced.contains("PATCH"), "skip_search_sync silences it: {unsynced}");

    const BAD: SearchIndex = SearchIndex::new("Posts!", &posts::TABLE)
        .fields(&[posts::USER_ID, users::NAME])
        .keys(&[posts::USER_ID])
        .weights(&[(posts::TITLE, 2), (users::NAME, 0), (users::NAME, 3)]);
    let bad = errors(|api| {
        api.search_engine(MemoryEngine::new());
        api.resource("posts", &posts::TABLE).search(&BAD, PAGE);
        api.resource("users", &users::TABLE)
            .insert()
            .fillable([users::NAME])
            .sync_search(&BAD);
    });
    for part in [
        "not lowercase",
        "not text",
        "not a column of `posts`",
        "both a field and a key",
        "is of table `posts`",
        "weight on `title`, which is not a field",
        "weight 0 on `name`",
        "`name` has two weights",
    ] {
        assert!(bad.contains(part), "{part}: {bad}");
    }

    const NO_KEYS: SearchIndex = SearchIndex::new("posts", &posts::TABLE).fields(&[posts::TITLE]);
    let keys = errors(|api| {
        api.search_engine(MemoryEngine::new());
        let nested = api.resource("posts", &posts::TABLE);
        nested.under(
            Parent::new("users", users::ID)
                .param("user_id")
                .link(posts::USER_ID),
        );
        nested
            .search(&NO_KEYS, PAGE)
            .where_eq(posts::TITLE, "x")
            .with_trashed();
        nested.soft_delete(posts::DELETED_AT);
    });
    for part in ["KERVAN-E048", "`user_id`", "`title`", "KERVAN-E050", "KERVAN-E051"] {
        assert!(keys.contains(part), "{part}: {keys}");
    }

    const TITLE_KEY: SearchIndex = SearchIndex::new("posts", &posts::TABLE)
        .fields(&[posts::TITLE])
        .keys(&[posts::USER_ID, posts::DELETED_AT])
        .soft_delete(posts::DELETED_AT);
    let q = errors(|api| {
        api.search_engine(MemoryEngine::new());
        let posts = api.resource("posts", &posts::TABLE);
        posts.soft_delete(posts::DELETED_AT);
        posts
            .search(&TITLE_KEY, PAGE)
            .filter(posts::TITLE, [Op::Eq])
            .filter(posts::USER_ID, [Op::Like])
            .filter(posts::DELETED_AT, [Op::Eq]);
    });
    let marked = errors(|api| {
        api.search_engine(MemoryEngine::new());
        let posts = api.resource("posts", &posts::TABLE);
        posts.soft_delete(posts::DELETED_AT);
        posts.search(&INDEX, PAGE).highlight([posts::USER_ID]);
    });
    assert!(marked.contains("KERVAN-E052") && marked.contains("`user_id`"), "{marked}");
    for part in ["`q` on `title`, but index", "opens like", "none: the engine does not compare"] {
        assert!(q.contains(part), "{part}: {q}");
    }

    let hidden = errors(|api| {
        api.search_engine(MemoryEngine::new());
        let posts = api.resource("posts", &posts::TABLE);
        posts.soft_delete(posts::DELETED_AT);
        posts.view(View::new(&posts::TABLE).hide([posts::USER_ID]));
        posts.search(&INDEX, PAGE);
    });
    assert!(hidden.contains("KERVAN-E049") && hidden.contains("allow_hidden"), "{hidden}");
    const ALLOWED: SearchIndex = INDEX.allow_hidden(&[(posts::USER_ID, "only used as a filter")]);
    let allowed = errors(|api| {
        api.search_engine(MemoryEngine::new());
        let posts = api.resource("posts", &posts::TABLE);
        posts.soft_delete(posts::DELETED_AT);
        posts.view(View::new(&posts::TABLE).hide([posts::USER_ID]));
        posts.search(&ALLOWED, PAGE);
    });
    assert!(allowed.is_empty(), "{allowed}");
}

#[tokio::test]
async fn sort_orders_in_the_engine_nulls_last_relevance_breaks_ties() {
    each_backend(ddl, |t| async move {
        let engine = Arc::new(MemoryEngine::new());
        let app = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api").search_engine_shared(engine.clone());
            api.resource("users", &users::TABLE)
                .insert()
                .fillable([users::EMAIL, users::NAME]);
            let posts = api.resource("posts", &posts::TABLE);
            posts.soft_delete(posts::DELETED_AT);
            posts
                .insert()
                .fillable([posts::TITLE, posts::USER_ID])
                .sync_search(&INDEX);
            posts.delete().sync_search(&INDEX);
            posts
                .search(&INDEX, PAGE)
                .fields([posts::ID, posts::TITLE, posts::USER_ID])
                .sortable([posts::USER_ID]);
            let users_posts = api.resource("posts", &posts::TABLE);
            users_posts.soft_delete(posts::DELETED_AT).under(
                Parent::new("users", users::ID)
                    .param("user_id")
                    .link(posts::USER_ID),
            );
            users_posts
                .search(&INDEX, PAGE)
                .default_sort([desc(posts::USER_ID)]);
            api.build().expect("build")
        };
        let client = app.test_client();
        for (email, name) in [("ada@example.com", "Ada"), ("bob@example.com", "Bob")] {
            client
                .post("/api/users", json!({ "email": email, "name": name }))
                .await;
        }
        // For the same user, the exact "rust" scores above the near "rusty": relevance breaks the
        // tie, though "rusty" was written first.
        for (title, user) in [("rusty", Some(1)), ("rust no author", None), ("rust by bob", Some(2)), ("rust", Some(1))]
        {
            let r = client
                .post("/api/posts", json!({ "title": title, "user_id": user }))
                .await;
            assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        }
        app.search_settled().await;

        let r = client
            .get("/api/posts/search?text=rust&sort=-user_id")
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let users: Vec<Value> = r.body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| row["user_id"].clone())
            .collect();
        assert_eq!(users, [json!(2), json!(1), json!(1), Value::Null], "[{}] desc, null last", t.name);

        let r = client.get("/api/posts/search?text=rust&sort=user_id").await;
        assert_eq!(
            titles(&r.body),
            ["rust", "rusty", "rust by bob", "rust no author"],
            "[{}] asc, null last, the better match first among equals",
            t.name
        );

        let r = client.get("/api/posts/search?text=rust&sort=title").await;
        assert_eq!(r.status, 400, "[{}] not sortable: {}", t.name, r.text);

        let r = client.get("/api/users/1/posts/search?text=rust").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(titles(&r.body).len(), 2, "[{}] default_sort runs", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn sort_only_on_keys_the_engine_orders_like_the_database_e051() {
    const USERS: SearchIndex = SearchIndex::new("users", &users::TABLE)
        .fields(&[users::NAME])
        .keys(&[users::EMAIL, users::AGE]);
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.search_engine(MemoryEngine::new());
    api.resource("users", &users::TABLE)
        .search(&USERS, PAGE)
        .sortable([users::AGE, users::EMAIL, users::NAME])
        .default_sort([desc(users::ID)]);
    let errors = api.build().err().expect("bad sorts");
    let text = errors.to_string();
    assert_eq!(errors.codes(), ["KERVAN-E051"; 3], "{text}");
    assert!(text.contains("`sort` on `email` (Varchar(255))"), "a text key: {text}");
    assert!(text.contains("`sort` on `name`, but index `users` does not keep it"), "a field: {text}");
    assert!(text.contains("`sort` on `id`, but index"), "default_sort too: {text}");
}
