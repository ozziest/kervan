//! `.cache(Cache::ttl(..))`: a repeated GET is answered from the store without running the
//! handler; the key keeps query strings and the scope's parts apart; a missing store or scope
//! is a build error.

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

pub const PER_TOKEN: CacheScope = CacheScope::new("per_token").header("authorization");
const PER_SESSION: CacheScope = CacheScope::new("per_session").cookie("session");
const EVERYONE: CacheScope = CacheScope::new("everyone");
const PER_TENANT: CacheScope = CacheScope::new("per_tenant").from("tenant", tenant_of);

fn tenant_of(req: &Request) -> Option<String> {
    req.header("x-tenant").map(str::to_string)
}

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api")
        .cache_store(MemoryStore::new())
        .cache_scopes(PER_TOKEN, []);
    let users = api.resource("users", &users::TABLE);
    users
        .list_all()
        .fields([users::ID, users::NAME])
        .cache(Cache::ttl(300));
    users.show().cache(Cache::ttl(300).without_header());
    users.insert().fillable([users::EMAIL, users::NAME]);
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn a_second_request_is_a_hit_and_skips_the_query() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        client
            .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada" }))
            .await;

        let first = client.get("/api/users/all").await;
        assert_eq!(first.status, 200, "[{}] {}", t.name, first.text);
        assert_eq!(first.header("x-kervan-cache").as_deref(), Some("Missed"));

        // A row written straight to the table is not seen until the entry expires.
        t.exec("INSERT INTO users (email, name) VALUES ('bob@example.com', 'Bob')")
            .await;
        let second = client.get("/api/users/all").await;
        assert_eq!(second.header("x-kervan-cache").as_deref(), Some("Hit"));
        assert_eq!(second.body, first.body, "[{}] the stored answer", t.name);

        let other_query = client.get("/api/users/all?fields=id").await;
        assert_eq!(other_query.header("x-kervan-cache").as_deref(), Some("Missed"));

        let other_user = client
            .with_header("authorization", "Bearer someone-else")
            .get("/api/users/all")
            .await;
        assert_eq!(other_user.header("x-kervan-cache").as_deref(), Some("Missed"));
        assert_eq!(other_user.body.as_array().map(Vec::len), Some(2), "[{}] fresh rows", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn errors_are_not_kept_and_the_header_can_be_left_out() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let missing = client.get("/api/users/1").await;
        assert_eq!(missing.status, 404, "[{}] {}", t.name, missing.text);
        assert_eq!(missing.header("x-kervan-cache"), None, "without_header");

        t.exec("INSERT INTO users (email, name) VALUES ('ada@example.com', 'Ada')")
            .await;
        let found = client.get("/api/users/1").await;
        assert_eq!(found.status, 200, "[{}] a 404 was not stored", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn cache_without_a_store_or_with_zero_ttl_is_e040() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let users = api.resource("users", &users::TABLE);
    users.list_all().cache(Cache::ttl(60));
    let errors = api.build().err().expect("no store").to_string();
    assert!(errors.contains("KERVAN-E040") && errors.contains("cache_store"), "{errors}");

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.cache_store(MemoryStore::new())
        .cache_scopes(PER_TOKEN, []);
    api.resource("users", &users::TABLE)
        .show()
        .cache(Cache::ttl(0));
    let errors = api.build().err().expect("zero ttl").to_string();
    assert!(errors.contains("KERVAN-E040") && errors.contains("ttl"), "{errors}");
}

#[tokio::test]
async fn the_scope_decides_who_shares_an_entry() {
    each_backend(ddl, |t| async move {
        let client = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api")
                .cache_store(MemoryStore::new())
                .cache_scopes(PER_SESSION, [EVERYONE, PER_TENANT]);
            let users = api.resource("users", &users::TABLE);
            users.list_all().cache(Cache::ttl(300)); // the default: PER_SESSION
            users.show().cache(Cache::ttl(300).scope(EVERYONE));
            users
                .paginate(PerPage { default: 10, min: 1, max: 10 })
                .cache(Cache::ttl(300).scope(PER_TENANT));
            users.insert().fillable([users::EMAIL, users::NAME]);
            api.build().expect("build").test_client()
        };
        client
            .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada" }))
            .await;
        let state = |r: &kervan::testing::TestResponse| r.header("x-kervan-cache");
        let as_session = |id: &str| client.with_header("cookie", &format!("theme=dark; session={id}"));

        // Per session: another session gets its own entry; other cookies and headers do not.
        assert_eq!(state(&as_session("ada").get("/api/users/all").await).as_deref(), Some("Missed"));
        assert_eq!(state(&as_session("ada").get("/api/users/all").await).as_deref(), Some("Hit"));
        assert_eq!(state(&as_session("bob").get("/api/users/all").await).as_deref(), Some("Missed"));
        let other_token = as_session("ada").with_header("authorization", "Bearer x");
        assert_eq!(state(&other_token.get("/api/users/all").await).as_deref(), Some("Hit"), "not in the scope");
        assert_eq!(state(&client.get("/api/users/all").await).as_deref(), Some("Missed"), "anonymous");
        assert_eq!(state(&client.get("/api/users/all").await).as_deref(), Some("Hit"), "anonymous share");

        // A scope with no parts: every client shares the entry.
        assert_eq!(state(&as_session("ada").get("/api/users/1").await).as_deref(), Some("Missed"));
        assert_eq!(state(&as_session("bob").get("/api/users/1").await).as_deref(), Some("Hit"));

        // A function part that returns None: the cache is not used at all.
        let r = client.get("/api/users").await;
        assert_eq!((r.status, state(&r).as_deref()), (200, Some("Bypass")), "[{}] {}", t.name, r.text);
        assert_eq!(state(&client.get("/api/users").await).as_deref(), Some("Bypass"), "nothing was stored");
        let tenant = client.with_header("x-tenant", "3");
        assert_eq!(state(&tenant.get("/api/users").await).as_deref(), Some("Missed"));
        assert_eq!(state(&tenant.get("/api/users").await).as_deref(), Some("Hit"));
        t
    })
    .await;
}

#[tokio::test]
async fn cache_scopes_are_required_registered_and_well_named_e055() {
    const BAD: CacheScope = CacheScope::new("bad")
        .header("no spaces")
        .cookie("a=b")
        .from(" ", tenant_of);
    const SAME_NAME: CacheScope = CacheScope::new("per_token");
    const UNLISTED: CacheScope = CacheScope::new("unlisted");

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.cache_store(MemoryStore::new());
    api.resource("users", &users::TABLE)
        .list_all()
        .cache(Cache::ttl(60));
    let errors = api.build().err().expect("no scopes");
    assert_eq!(errors.codes(), ["KERVAN-E055"], "{errors}");

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.cache_store(MemoryStore::new())
        .cache_scopes(PER_TOKEN, [BAD, SAME_NAME]);
    api.resource("users", &users::TABLE)
        .list_all()
        .cache(Cache::ttl(60).scope(UNLISTED));
    let errors = api.build().err().expect("bad scopes");
    // twice the same name, a bad header, a bad cookie, an unnamed .from, an unlisted scope
    assert_eq!(errors.codes(), ["KERVAN-E055"; 5], "{errors}");
}

mod tagged {
    use crate::common::schema::{ddl, posts, relations, users};
    use crate::common::{TestDb, each_backend};
    use kervan::prelude::*;
    use kervan::testing::TestClient;
    use serde_json::json;

    fn app(t: &TestDb) -> TestClient {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api")
            .cache_store(MemoryStore::new())
            .cache_scopes(super::PER_TOKEN, []);
        let posts = api.resource("posts", &posts::TABLE);
        posts
            .list_all()
            .include(relations::POST_AUTHOR, View::raw(&users::TABLE))
            .cache(Cache::ttl(300).tagged());
        posts
            .insert()
            .fillable([posts::TITLE, posts::USER_ID])
            .invalidate_cache();
        let users = api.resource("users", &users::TABLE);
        users
            .patch()
            .fillable([users::NAME])
            .invalidate_cache()
            .transaction();
        users
            .insert()
            .fillable([users::EMAIL, users::NAME])
            .skip_cache_invalidation("a new user changes no post");
        api.build().expect("build").test_client()
    }

    #[tokio::test]
    async fn a_write_to_the_table_or_an_included_table_clears_the_entry() {
        each_backend(ddl, |t| async move {
            let client = app(&t);
            client
                .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada" }))
                .await;
            client
                .post("/api/posts", json!({ "title": "First", "user_id": 1 }))
                .await;

            let url = "/api/posts/all?with=author";
            assert_eq!(client.get(url).await.header("x-kervan-cache").as_deref(), Some("Missed"));
            assert_eq!(client.get(url).await.header("x-kervan-cache").as_deref(), Some("Hit"));

            // users is read through the include: patching a user clears the posts entry.
            let patched = client
                .patch("/api/users/1", json!({ "name": "Ada L." }))
                .await;
            assert_eq!(patched.status, 200, "[{}] {}", t.name, patched.text);
            let fresh = client.get(url).await;
            assert_eq!(fresh.header("x-kervan-cache").as_deref(), Some("Missed"));
            assert_eq!(fresh.body[0]["author"]["name"], "Ada L.", "[{}]", t.name);

            // The skipped endpoint leaves the entry.
            client
                .post("/api/users", json!({ "email": "bob@example.com", "name": "Bob" }))
                .await;
            assert_eq!(client.get(url).await.header("x-kervan-cache").as_deref(), Some("Hit"));

            // A new post clears it.
            client
                .post("/api/posts", json!({ "title": "Second", "user_id": 1 }))
                .await;
            let after = client.get(url).await;
            assert_eq!(after.header("x-kervan-cache").as_deref(), Some("Missed"));
            assert_eq!(after.body.as_array().map(Vec::len), Some(2), "[{}]", t.name);
            t
        })
        .await;
    }

    #[tokio::test]
    async fn a_write_without_a_cache_decision_is_e043() {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.cache_store(MemoryStore::new())
            .cache_scopes(super::PER_TOKEN, []);
        api.resource("posts", &posts::TABLE)
            .list_all()
            .include(relations::POST_AUTHOR, View::raw(&users::TABLE))
            .cache(Cache::ttl(60).tagged());
        api.resource("users", &users::TABLE).delete();
        let errors = api.build().err().expect("E043").to_string();
        assert!(errors.contains("KERVAN-E043") && errors.contains("`users`"), "{errors}");
    }

    #[tokio::test]
    async fn invalidate_without_a_store_is_e040() {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.resource("users", &users::TABLE)
            .delete()
            .invalidate_cache();
        let errors = api.build().err().expect("E040").to_string();
        assert!(errors.contains("KERVAN-E040"), "{errors}");
    }
}

mod by_hand {
    use crate::common::schema::{ddl, users};
    use crate::common::{TestDb, each_backend};
    use kervan::RequestCtx;
    use kervan::prelude::*;
    use kervan::route;
    use kervan::testing::TestClient;
    use serde_json::json;

    type Ctx = RequestCtx<()>;

    /// Renames every user with raw SQL, clears the cache, then answers with `?status=`.
    async fn rename_all(ctx: Ctx) -> Result<Response, Halt> {
        ctx.db
            .raw_execute("UPDATE users SET name = $1", [json!("Renamed")])
            .await?;
        ctx.db.invalidate_cache(&users::TABLE).await;
        let status = if ctx.req.query_param("fail").is_some() { StatusCode::BAD_REQUEST } else { StatusCode::OK };
        Ok(Response::json(status, json!({})))
    }

    fn app(t: &TestDb, transaction: bool) -> TestClient {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api")
            .cache_store(MemoryStore::new())
            .cache_scopes(super::PER_TOKEN, []);
        let users = api.resource("users", &users::TABLE);
        users.list_all().cache(Cache::ttl(300).tagged());
        users
            .insert()
            .fillable([users::EMAIL, users::NAME])
            .invalidate_cache();
        let rename = users.route(route::post("/rename"));
        if transaction {
            rename.transaction();
        }
        rename.handler(rename_all);
        api.build().expect("build").test_client()
    }

    async fn cached_name(client: &TestClient) -> (Option<String>, Value) {
        let r = client.get("/api/users/all").await;
        (r.header("x-kervan-cache"), r.body[0]["name"].clone())
    }

    #[tokio::test]
    async fn without_a_transaction_it_clears_now() {
        each_backend(ddl, |t| async move {
            let client = app(&t, false);
            client
                .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada" }))
                .await;
            cached_name(&client).await;
            assert_eq!(cached_name(&client).await.0.as_deref(), Some("Hit"));
            client.post("/api/users/rename", json!({})).await;
            assert_eq!(cached_name(&client).await, (Some("Missed".into()), json!("Renamed")), "[{}]", t.name);
            t
        })
        .await;
    }

    #[tokio::test]
    async fn inside_a_transaction_it_waits_for_the_commit() {
        each_backend(ddl, |t| async move {
            let client = app(&t, true);
            client
                .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada" }))
                .await;
            cached_name(&client).await;

            // Rolled back: the rows did not change, and the entry is kept.
            let failed = client.post("/api/users/rename?fail=1", json!({})).await;
            assert_eq!(failed.status, 400, "[{}] {}", t.name, failed.text);
            assert_eq!(cached_name(&client).await, (Some("Hit".into()), json!("Ada")), "[{}]", t.name);

            client.post("/api/users/rename", json!({})).await;
            assert_eq!(cached_name(&client).await, (Some("Missed".into()), json!("Renamed")), "[{}]", t.name);
            t
        })
        .await;
    }
}
