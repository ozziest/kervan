//! `OpenSearch` (feature `opensearch`) against a real cluster at `KERVAN_TEST_OPENSEARCH_URL`.
//! The same flow as `search.rs` with `MemoryEngine`, plus what only a real engine shows: the
//! mapping, the alias swap of a reindex and the query body.

use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::BuiltApp;
use kervan::prelude::*;
use kervan::search::OpenSearch;
use serde_json::{Value, json};

const INDEX: SearchIndex = SearchIndex::new("posts", &posts::TABLE)
    .fields(&[posts::TITLE])
    .keys(&[posts::USER_ID])
    .soft_delete(posts::DELETED_AT);

const PAGE: PerPage = PerPage { default: 10, min: 1, max: 50 };

/// A fresh index prefix per test and backend, so runs never see each other's documents.
fn engine() -> OpenSearch {
    let url = std::env::var("KERVAN_TEST_OPENSEARCH_URL")
        .expect("set KERVAN_TEST_OPENSEARCH_URL (e.g. http://127.0.0.1:9200) to run the `opensearch` feature tests");
    OpenSearch::connect(&url)
        .expect("OpenSearch URL")
        .index_prefix(&format!("kervan-test-{}", uuid::Uuid::new_v4()))
        .wait_for_refresh()
}

fn app(t: &TestDb, engine: OpenSearch) -> BuiltApp<()> {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api").search_engine(engine);
    api.resource("users", &users::TABLE)
        .insert()
        .fillable([users::EMAIL, users::NAME]);
    let posts = api.resource("posts", &posts::TABLE);
    posts.soft_delete(posts::DELETED_AT);
    posts
        .insert()
        .fillable([posts::TITLE, posts::USER_ID])
        .sync_search(&INDEX);
    posts.patch().fillable([posts::TITLE]).sync_search(&INDEX);
    posts.delete().sync_search(&INDEX);
    posts
        .search(&INDEX, PAGE)
        .filter(posts::USER_ID, Ops::COMPARE)
        .filter(posts::USER_ID, Ops::SET)
        .filter(posts::USER_ID, Ops::NULLS)
        .sortable([posts::USER_ID]);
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

#[tokio::test]
async fn opensearch_sync_search_and_reindex() {
    each_backend(ddl, |t| async move {
        let app = app(&t, engine());
        app.ensure_search_indexes().await.expect("create the index");
        app.ensure_search_indexes()
            .await
            .expect("an existing index is left as it is");
        assert_eq!(app.check_search_indexes().await.expect("check"), Vec::<String>::new());

        let client = app.test_client();
        for (email, name) in [("ada@example.com", "Ada"), ("bob@example.com", "Bob")] {
            client
                .post("/api/users", json!({ "email": email, "name": name }))
                .await;
        }
        for (title, user) in [("Async Rust in practice", 1), ("Rust macros", 2), ("Gardening notes", 1)] {
            let r = client
                .post("/api/posts", json!({ "title": title, "user_id": user }))
                .await;
            assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        }
        app.search_settled().await;

        let found = client.get("/api/posts/search?text=rust").await;
        assert_eq!(found.status, 200, "[{}] {}", t.name, found.text);
        assert_eq!(found.body["pagination"]["total"], 2, "[{}] {}", t.name, found.text);
        let typo = client.get("/api/posts/search?text=gardning").await;
        assert_eq!(titles(&typo.body), ["Gardening notes"], "[{}] {}", t.name, typo.text);
        let nested = client.get("/api/users/2/posts/search?text=rust").await;
        assert_eq!(titles(&nested.body), ["Rust macros"], "[{}] {}", t.name, nested.text);

        // `q` on a key, with SQL's meaning of `<>` and null.
        let q = |filter: &str| format!("/api/posts/search?text=rust&q={}", crate::query::urlencode(filter));
        for (filter, total) in [
            (r#"{"user_id.$gt":1}"#, 1),
            (r#"{"user_id.$not":2}"#, 1),
            (r#"{"user_id.$in":[1,2]}"#, 2),
            (r#"{"user_id.$notIn":[1]}"#, 1),
            (r#"{"user_id":null}"#, 0),
            (r#"{"user_id":1,"$or.user_id":2}"#, 2),
        ] {
            let r = client.get(&q(filter)).await;
            assert_eq!(r.body["pagination"]["total"], total, "[{}] {filter}: {}", t.name, r.text);
        }

        // Lucene syntax is plain words: no error, no wildcard, no field query.
        for text in ["*", "title:rust", "%2F.*%2F", "rust%20AND%20(", "%22unclosed"] {
            let r = client.get(&format!("/api/posts/search?text={text}")).await;
            assert_eq!(r.status, 200, "[{}] {text}: {}", t.name, r.text);
        }
        let wildcard = client.get("/api/posts/search?text=*").await;
        assert_eq!(wildcard.body["pagination"]["total"], 0, "[{}] `*` is not match-all", t.name);

        client
            .patch("/api/posts/3", json!({ "title": "Compost basics" }))
            .await;
        assert_eq!(client.delete("/api/posts/2").await.status, 204);
        app.search_settled().await;
        assert!(titles(&client.get("/api/posts/search?text=gardening").await.body).is_empty(), "[{}]", t.name);
        assert_eq!(titles(&client.get("/api/posts/search?text=rust").await.body), ["Async Rust in practice"]);

        // Reindex: a row written behind Kervan's back shows up after the alias swap.
        t.exec("INSERT INTO posts (title, user_id) VALUES ('Rust behind the back', 2)")
            .await;
        assert_eq!(app.reindex_search("posts").await.expect("reindex"), 3, "[{}] soft-deleted left out", t.name);
        let after = client.get("/api/posts/search?text=rust").await;
        assert_eq!(after.body["pagination"]["total"], 2, "[{}] {}", t.name, after.text);
        assert_eq!(app.check_search_indexes().await.expect("check"), Vec::<String>::new());

        // `sort` on a key: the engine orders, null last in both directions, then relevance.
        client
            .post("/api/posts", json!({ "title": "Rust without an author", "user_id": null }))
            .await;
        app.search_settled().await;
        let order = |sort: &'static str| {
            let client = &client;
            async move {
                titles(
                    &client
                        .get(&format!("/api/posts/search?text=rust&sort={sort}"))
                        .await
                        .body,
                )
            }
        };
        assert_eq!(
            order("user_id").await,
            ["Async Rust in practice", "Rust behind the back", "Rust without an author"],
            "[{}]",
            t.name
        );
        assert_eq!(
            order("-user_id").await,
            ["Rust behind the back", "Async Rust in practice", "Rust without an author"],
            "[{}]",
            t.name
        );
        t
    })
    .await;
}

#[tokio::test]
async fn opensearch_down_is_503_and_the_write_still_succeeds() {
    each_backend(ddl, |t| async move {
        // Nothing listens on port 9 (discard): every call fails fast.
        let down = OpenSearch::connect("http://127.0.0.1:9").expect("URL");
        let app = app(&t, down);
        let client = app.test_client();
        client
            .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada" }))
            .await;
        let r = client
            .post("/api/posts", json!({ "title": "Kept", "user_id": 1 }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let r = client.get("/api/posts/search?text=kept").await;
        assert_eq!(r.status, 503, "[{}] {}", t.name, r.text);
        assert!(app.ensure_search_indexes().await.is_err());
        t
    })
    .await;
}
