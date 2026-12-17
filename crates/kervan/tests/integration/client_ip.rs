//! `AppConfig::client_ip`: rate limits by IP behind a proxy and behind Cloudflare, and a forged
//! header that does not get past them.

use std::time::Duration;

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::rate_limit::{KeyBy, RateLimit};
use kervan::testing::TestClient;
use kervan::{ClientIp, RequestCtx};
use serde_json::json;

struct State {
    signups: RateLimit,
}

async fn limit_signups(ctx: RequestCtx<State>) -> HookResult<RequestCtx<State>> {
    ctx.state.signups.check(&ctx.req).await?;
    Ok(ctx)
}

fn app(t: &TestDb, client_ip: ClientIp) -> TestClient {
    let state = State { signups: RateLimit::new("signup", 1, Duration::from_secs(60)).key(KeyBy::Ip) };
    let mut api = Api::new(AppConfig { client_ip, ..AppConfig::default() }, t.db.clone(), state);
    api.prefix("/api");
    api.resource("users", &users::TABLE)
        .insert()
        .middleware(limit_signups)
        .fillable([users::EMAIL, users::NAME]);
    api.build().expect("build").test_client()
}

async fn signup(client: &TestClient, n: u32) -> u16 {
    client
        .post("/api/users", json!({ "email": format!("{n}@x.io"), "name": "Ada" }))
        .await
        .status
}

#[tokio::test]
async fn a_forged_forwarded_for_does_not_get_past_the_limit() {
    each_backend(ddl, |t| async move {
        // No proxy configured: the header is ignored, the peer counts.
        let client = app(&t, ClientIp::direct()).from_peer("203.0.113.9");
        assert_eq!(signup(&client.with_header("x-forwarded-for", "1.1.1.1"), 1).await, 201, "[{}]", t.name);
        assert_eq!(signup(&client.with_header("x-forwarded-for", "2.2.2.2"), 2).await, 429, "[{}]", t.name);

        // Behind a proxy: a client prepends a new address each time, the proxy appends the real one.
        let client = app(&t, ClientIp::forwarded_for(["10.0.0.0/8"])).from_peer("10.0.0.1");
        let forged = |fake: &str| client.with_header("x-forwarded-for", &format!("{fake}, 198.51.100.7"));
        assert_eq!(signup(&forged("1.1.1.1"), 3).await, 201, "[{}]", t.name);
        assert_eq!(signup(&forged("2.2.2.2"), 4).await, 429, "[{}]", t.name);
        // Another real client has its own bucket.
        let other = client.with_header("x-forwarded-for", "198.51.100.8");
        assert_eq!(signup(&other, 5).await, 201, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn cloudflare_connecting_ip_only_from_cloudflare() {
    each_backend(ddl, |t| async move {
        let app = app(&t, ClientIp::cloudflare());
        let edge = app.from_peer("104.16.0.1");
        assert_eq!(signup(&edge.with_header("cf-connecting-ip", "198.51.100.7"), 1).await, 201, "[{}]", t.name);
        assert_eq!(signup(&edge.with_header("cf-connecting-ip", "198.51.100.8"), 2).await, 201, "[{}]", t.name);
        assert_eq!(signup(&edge.with_header("cf-connecting-ip", "198.51.100.7"), 3).await, 429, "[{}]", t.name);
        // Straight to the origin with the header: the peer counts, not the header.
        let direct = app.from_peer("203.0.113.9");
        assert_eq!(signup(&direct.with_header("cf-connecting-ip", "1.1.1.1"), 4).await, 201, "[{}]", t.name);
        assert_eq!(signup(&direct.with_header("cf-connecting-ip", "2.2.2.2"), 5).await, 429, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn trusting_everyone_is_refused_at_startup() {
    let config = AppConfig { client_ip: ClientIp::forwarded_for(["0.0.0.0/0", "nginx"]), ..AppConfig::default() };
    let api = Api::new(config, Database::lazy_for_tests(), ());
    let errors = api.build().err().expect("build fails").to_string();
    assert_eq!(errors.matches("KERVAN-E100").count(), 2, "{errors}");
}
