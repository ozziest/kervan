//! `RedisStore` (feature `redis`) against a real Redis at `KERVAN_TEST_REDIS_URL`. Two apps built
//! separately stand for two server processes: they must share cache entries, invalidations and
//! rate limit counters.

use std::time::Duration;

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::rate_limit::{KeyBy, RateLimit};
use kervan::testing::TestClient;
use kervan::{RedisStore, RequestCtx};
use serde_json::json;

/// The outage test pauses the whole server, so the Redis tests take turns.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A fresh namespace per test run, so runs and tests never see each other's keys.
fn unique(what: &str) -> &'static str {
    Box::leak(format!("kervan-test-{what}-{}", uuid::Uuid::new_v4()).into_boxed_str())
}

async fn store(namespace: &'static str) -> RedisStore {
    let url = std::env::var("KERVAN_TEST_REDIS_URL")
        .expect("set KERVAN_TEST_REDIS_URL (e.g. redis://127.0.0.1:6379) to run the `redis` feature tests");
    RedisStore::connect(&url)
        .await
        .expect("connect to Redis")
        .namespace(namespace)
}

const SECRET: &str = "a-test-secret-of-at-least-32-bytes!!";

async fn secured(namespace: &'static str) -> RedisStore {
    store(namespace)
        .await
        .key_secret(SECRET)
        .expect("a long enough secret")
}

#[tokio::test]
async fn rate_limit_keys_are_hashed_and_need_a_secret() {
    let _turn = TURN.lock().await;
    let namespace = unique("rate-hash");
    let without = RateLimit::new("login", 5, Duration::from_secs(60)).store(store(namespace).await);
    assert!(without.is_err_and(|e| e.to_string().contains("key secret")), "a store without a secret is refused");

    let limit = RateLimit::new("login", 5, Duration::from_secs(60))
        .key(KeyBy::Header("x-client"))
        .store(secured(namespace).await)
        .expect("a store with a secret");
    let req = Request::test().with_header("x-client", "203.0.113.7");
    assert!(limit.check(&req).await.is_ok());

    let url = std::env::var("KERVAN_TEST_REDIS_URL").unwrap_or_default();
    let mut connection = redis::Client::open(url)
        .and_then(|c| c.get_connection())
        .expect("redis");
    let keys: Vec<String> = redis::cmd("KEYS")
        .arg(format!("{namespace}-rate-limit:*"))
        .query(&mut connection)
        .expect("keys");
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert!(keys[0].starts_with(&format!("{namespace}-rate-limit:login:")), "{keys:?}");
    assert!(!keys[0].contains("203.0.113.7"), "no client key in clear: {keys:?}");
}

fn app(t: &TestDb, redis: RedisStore, prefix: &'static str) -> TestClient {
    let redis = redis.key_secret(SECRET).expect("a long enough secret");
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api")
        .cache_store(redis)
        .cache_scopes(CacheScope::new("everyone"), []);
    let users = api.resource("users", &users::TABLE);
    users
        .list_all()
        .cache(Cache::ttl(300).tagged().prefix(prefix));
    users
        .insert()
        .fillable([users::EMAIL, users::NAME])
        .invalidate_cache();
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn two_processes_share_entries_and_invalidations() {
    let _turn = TURN.lock().await;
    each_backend(ddl, |t| async move {
        let namespace = unique("cache");
        let prefix = unique("entries");
        let one = app(&t, store(namespace).await, prefix);
        let two = app(&t, store(namespace).await, prefix);
        one.post("/api/users", json!({ "email": "ada@example.com", "name": "Ada" }))
            .await;

        let cache = |r: &kervan::testing::TestResponse| r.header("x-kervan-cache");
        let first = one.get("/api/users/all").await;
        assert_eq!(cache(&first).as_deref(), Some("Missed"), "[{}] {}", t.name, first.text);
        let other = two.get("/api/users/all").await;
        assert_eq!(cache(&other).as_deref(), Some("Hit"), "[{}] stored by the other process", t.name);
        assert_eq!(other.body, first.body);

        // A write on process two clears what process one stored.
        two.post("/api/users", json!({ "email": "grace@example.com", "name": "Grace" }))
            .await;
        let fresh = one.get("/api/users/all").await;
        assert_eq!(cache(&fresh).as_deref(), Some("Missed"), "[{}]", t.name);
        assert_eq!(fresh.body.as_array().map(Vec::len), Some(2));
        t
    })
    .await;
}

#[tokio::test]
async fn cache_keys_are_hashed_and_need_a_secret() {
    let _turn = TURN.lock().await;
    let namespace = unique("secret");
    let short = store(namespace).await.key_secret("too short");
    assert!(short.is_err_and(|e| e.to_string().contains("32")), "a short secret is refused");

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.cache_store(store(namespace).await)
        .cache_scopes(CacheScope::new("everyone"), []);
    api.resource("users", &users::TABLE)
        .list_all()
        .cache(Cache::ttl(60));
    let errors = api.build().err().expect("no secret");
    assert!(errors.codes() == ["KERVAN-E040"] && errors.to_string().contains("key_secret"), "{errors}");

    each_backend(ddl, |t| async move {
        let prefix = unique("hashed");
        let client = app(&t, store(namespace).await, prefix);
        client
            .with_header("authorization", "Bearer ada-token")
            .get("/api/users/all")
            .await;
        let url = std::env::var("KERVAN_TEST_REDIS_URL").unwrap_or_default();
        let mut connection = redis::Client::open(url)
            .and_then(|c| c.get_connection())
            .expect("redis");
        let keys: Vec<String> = redis::cmd("KEYS")
            .arg(format!("{prefix}:*"))
            .query(&mut connection)
            .expect("keys");
        assert_eq!(keys.len(), 1, "[{}] {keys:?}", t.name);
        assert!(keys[0].starts_with(&format!("{prefix}:everyone:")), "{keys:?}");
        assert!(!keys[0].contains("users") && !keys[0].contains("ada"), "no value in clear: {keys:?}");
        t
    })
    .await;
}

struct State {
    limit: RateLimit,
}

async fn limited(ctx: RequestCtx<State>) -> Result<Response, Halt> {
    ctx.state.limit.check(&ctx.req).await?;
    Ok(Response::ok(json!({})))
}

async fn limited_app(t: &TestDb, namespace: &'static str) -> TestClient {
    let limit = RateLimit::new("ping", 2, Duration::from_secs(60))
        .key(KeyBy::Header("x-client"))
        .store(secured(namespace).await)
        .expect("a store with a secret");
    let mut api = Api::new(AppConfig::default(), t.db.clone(), State { limit });
    api.route(kervan::route::get("/ping")).handler(limited);
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn two_processes_share_rate_limit_counters() {
    let _turn = TURN.lock().await;
    each_backend(ddl, |t| async move {
        let namespace = unique("rate");
        let one = limited_app(&t, namespace)
            .await
            .with_header("x-client", "a");
        let two = limited_app(&t, namespace)
            .await
            .with_header("x-client", "a");
        assert_eq!(one.get("/ping").await.status, 200);
        assert_eq!(two.get("/ping").await.status, 200);
        let third = one.get("/ping").await;
        assert_eq!(third.status, 429, "[{}] counted across processes: {}", t.name, third.text);
        assert!(
            third
                .header("retry-after")
                .is_some_and(|s| s.parse::<u64>().is_ok_and(|n| (1..=60).contains(&n)))
        );
        let other_client = limited_app(&t, namespace)
            .await
            .with_header("x-client", "b")
            .get("/ping")
            .await;
        assert_eq!(other_client.status, 200, "[{}] per client key", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_bad_url_fails_at_startup() {
    let error = RedisStore::connect("redis://127.0.0.1:1")
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(error.contains("cannot connect to Redis"), "{error}");
}

/// Makes Redis stop answering for `millis` (the connection stays open), like a stalled server.
async fn pause_redis(millis: u64) {
    let url = std::env::var("KERVAN_TEST_REDIS_URL").unwrap_or_default();
    let client = redis::Client::open(url.as_str()).expect("url");
    let mut connection = client
        .get_multiplexed_async_connection()
        .await
        .expect("connect");
    let _: () = redis::cmd("CLIENT")
        .arg("PAUSE")
        .arg(millis)
        .arg("ALL")
        .query_async(&mut connection)
        .await
        .expect("CLIENT PAUSE");
}

#[tokio::test]
async fn an_outage_skips_the_cache_and_fails_open_unless_closed() {
    let _turn = TURN.lock().await;
    each_backend(ddl, |t| async move {
        let namespace = unique("outage");
        let cached = app(&t, store(namespace).await, unique("entries"));
        let open = limited_app(&t, namespace)
            .await
            .with_header("x-client", "a");
        let closed = {
            let limit = RateLimit::new("closed", 5, Duration::from_secs(60))
                .store(secured(namespace).await)
                .expect("a store with a secret")
                .fail_closed();
            let mut api = Api::new(AppConfig::default(), t.db.clone(), State { limit });
            api.route(kervan::route::get("/ping")).handler(limited);
            api.build().expect("build").test_client()
        };

        pause_redis(5000).await;
        let started = std::time::Instant::now();
        let list = cached.get("/api/users/all").await;
        assert_eq!(list.status, 200, "[{}] the request runs without the cache: {}", t.name, list.text);
        assert_eq!(open.get("/ping").await.status, 200, "[{}] fails open", t.name);
        let refused = closed.get("/ping").await;
        assert_eq!(refused.status, 503, "[{}] fail_closed: {}", t.name, refused.text);
        // About one second per request (the response timeout), not the whole pause.
        assert!(started.elapsed() < Duration::from_millis(4500), "timeouts kept it short: {:?}", started.elapsed());

        tokio::time::sleep(Duration::from_millis(5200).saturating_sub(started.elapsed())).await;
        assert_eq!(closed.get("/ping").await.status, 200, "[{}] back after the outage", t.name);
        t
    })
    .await;
}
