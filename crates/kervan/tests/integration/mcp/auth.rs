//! `Api::mcp_auth`: the rules Kervan applies to every token, whatever `verify` says.

use std::sync::Arc;

use kervan::prelude::*;
use serde_json::json;

use super::{Ctx, app, result, text};
use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};

const PUBLIC_URL: &str = "http://localhost:3000";
const STAFF: McpProfile = McpProfile::new("staff").methods(&[McpMethod::Get, McpMethod::Post]);
const ENDPOINT: &str = "/api/mcp/staff";
const RESOURCE: &str = "http://localhost:3000/api/mcp/staff";
const METADATA: &str = "http://localhost:3000/.well-known/oauth-protected-resource/api/mcp/staff";
const PER_TOKEN: CacheScope = CacheScope::new("per_token").header("authorization");

async fn verify(token: String, _state: Arc<()>) -> Result<TokenInfo, TokenError> {
    let later = chrono::Utc::now() + chrono::Duration::hours(1);
    let info = |audience: &str, scopes: &[&str], expires_at| TokenInfo {
        subject: format!("user:{token}"),
        audience: vec![audience.to_string()],
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
        expires_at,
    };
    match token.as_str() {
        "reader" => Ok(info(RESOURCE, &["users:read"], later)),
        "writer" => Ok(info(RESOURCE, &["users:read", "users:write"], later)),
        "elsewhere" => Ok(info("https://other.example.com/mcp", &["users:read"], later)),
        "expired" => Ok(info(RESOURCE, &["users:read"], chrono::Utc::now() - chrono::Duration::seconds(1))),
        "down" => Err(TokenError::Unavailable("auth server timeout".into())),
        _ => Err(TokenError::Invalid),
    }
}

/// Who the route thinks calls, and whether the token reached it.
async fn whoami(ctx: Ctx) -> Result<Response, Halt> {
    Ok(Response::ok(json!({
        "subject": ctx.req.mcp_token().map(|t| t.subject.clone()),
        "profile": ctx.req.mcp().map(|c| c.profile),
        "authorization": ctx.req.header("authorization"),
    })))
}

fn setup(t: &TestDb) -> kervan::BuiltApp<()> {
    app(t, |api| {
        let users = api.resource("users", &users::TABLE);
        users
            .paginate(PerPage { default: 10, min: 1, max: 10 })
            .cache(Cache::ttl(300))
            .mcp(
                McpTool::new("Lists users.")
                    .profile(STAFF)
                    .requires_scope("users:read"),
            );
        users.insert().fillable([users::EMAIL, users::NAME]).mcp(
            McpTool::new("Adds a user.")
                .profile(STAFF)
                .requires_scope("users:write"),
        );
        api.route(route::get("/whoami")).handler(whoami).mcp(
            McpTool::new("Says who calls.")
                .profile(STAFF)
                .name("whoami"),
        );
        api.cache_store(MemoryStore::new())
            .cache_scopes(PER_TOKEN, []);
        api.mcp_profiles(STAFF, []);
        api.mcp_auth(McpAuth::new(PUBLIC_URL, verify).authorization_server("https://auth.example.com"));
    })
}

#[tokio::test]
async fn a_request_without_a_good_token_is_refused_with_a_challenge() {
    each_backend(ddl, |t| async move {
        let app = setup(&t);
        let client = app.test_client();
        let list = |client: kervan::testing::TestClient| async move {
            client.mcp_request(ENDPOINT, "tools/list", json!({})).await
        };

        let r = list(client.clone()).await;
        assert_eq!(r.status, 401);
        assert_eq!(
            r.header("www-authenticate").unwrap_or_default(),
            format!("Bearer resource_metadata=\"{METADATA}\"")
        );

        for (token, status, error) in [
            ("nobody", 401, "The token is not valid."),
            ("elsewhere", 401, "The token was not issued for this server."),
            ("expired", 401, "The token has expired."),
            ("down", 503, "The token cannot be checked now."),
        ] {
            let r = list(client.with_header("authorization", &format!("Bearer {token}"))).await;
            assert_eq!((r.status, r.body["error"]["message"].as_str()), (status, Some(error)), "{token}");
            if status == 401 {
                let challenge = r.header("www-authenticate").unwrap_or_default();
                assert!(challenge.contains("error=\"invalid_token\""), "{challenge}");
            }
        }

        // Never in the query string, even a good one.
        let r = client
            .with_header("authorization", "Bearer reader")
            .mcp_request(&format!("{ENDPOINT}?access_token=reader"), "tools/list", json!({}))
            .await;
        assert_eq!(r.status, 400);

        let r = list(client.with_header("authorization", "Bearer reader")).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(result(&r)["cacheScope"], "private");
        t
    })
    .await;
}

#[tokio::test]
async fn a_missing_scope_is_403_with_every_scope_the_tool_needs() {
    each_backend(ddl, |t| async move {
        let app = setup(&t);
        let reader = app
            .test_client()
            .with_header("authorization", "Bearer reader");
        let body = json!({ "body": { "email": "ada@example.com", "name": "Ada" } });
        let r = reader
            .mcp_call(ENDPOINT, "post_api_users", body.clone())
            .await;
        assert_eq!(r.status, 403);
        assert_eq!(
            r.header("www-authenticate").unwrap_or_default(),
            format!("Bearer resource_metadata=\"{METADATA}\", error=\"insufficient_scope\", scope=\"users:write\"")
        );
        assert_eq!(t.count("users").await, 0, "[{}]", t.name);

        let writer = app
            .test_client()
            .with_header("authorization", "Bearer writer");
        let r = writer.mcp_call(ENDPOINT, "post_api_users", body).await;
        assert_eq!(result(&r)["isError"], false, "[{}] {}", t.name, r.text);
        assert_eq!(t.count("users").await, 1);
        t
    })
    .await;
}

#[tokio::test]
async fn the_route_reads_the_checked_token_and_never_sees_it() {
    each_backend(ddl, |t| async move {
        let app = setup(&t);
        let client = app
            .test_client()
            .with_header("authorization", "Bearer reader");
        let r = client.mcp_call(ENDPOINT, "whoami", json!({})).await;
        assert_eq!(
            result(&r)["structuredContent"],
            json!({ "subject": "user:reader", "profile": "staff", "authorization": null }),
            "[{}] {}",
            t.name,
            r.text
        );
        // A plain HTTP request has no MCP call, whatever it sends.
        let r = client.get("/api/whoami").await;
        assert_eq!(r.body, json!({ "subject": null, "profile": null, "authorization": "Bearer reader" }));
        t
    })
    .await;
}

#[tokio::test]
async fn calls_with_a_token_skip_the_cache() {
    each_backend(ddl, |t| async move {
        let app = setup(&t);
        let client = app
            .test_client()
            .with_header("authorization", "Bearer reader");
        let count = |client: kervan::testing::TestClient| async move {
            let r = client.mcp_call(ENDPOINT, "get_api_users", json!({})).await;
            result(&r)["structuredContent"]["data"]
                .as_array()
                .map(Vec::len)
                .unwrap_or(99)
        };
        assert_eq!(count(client.clone()).await, 0);
        t.exec("INSERT INTO users (email, name) VALUES ('ada@example.com', 'Ada')")
            .await;
        assert_eq!(count(client.clone()).await, 1, "[{}] the first answer was not reused", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn the_metadata_document_names_the_resource_and_its_servers() {
    each_backend(ddl, |t| async move {
        let app = setup(&t);
        let r = app
            .test_client()
            .get("/.well-known/oauth-protected-resource/api/mcp/staff")
            .await;
        assert_eq!(
            r.body,
            json!({
                "resource": RESOURCE,
                "authorization_servers": ["https://auth.example.com"],
                "scopes_supported": ["users:read", "users:write"],
                "bearer_methods_supported": ["header"],
            })
        );
        let _ = text;
        t
    })
    .await;
}

/// `McpAuth::jwt`: the JWTs an auth signs are MCP tokens too, when their `aud` is the endpoint.
#[cfg(feature = "jwt")]
#[tokio::test]
async fn mcp_auth_verifies_the_jwts_of_a_jwt_guard() {
    use kervan::auth::{AuthUsers, Guard, JwtKeys};
    const SECRET: &str = "a test secret that is long enough to sign with";
    const PASSWORD: Column = Column::new("users", "password_hash", ColumnType::Varchar(255)).nullable();
    const SIGN_INS: Table = Table::new("users", users::ID, &[users::ID, users::EMAIL, PASSWORD]);
    const LOGINS: AuthUsers =
        AuthUsers { table: &SIGN_INS, login: users::EMAIL, password: PASSWORD, verified_at: None };
    fn scopes(_: &Record) -> Result<Map<String, Value>, Halt> {
        let mut claims = Map::new();
        claims.insert("scope".into(), "users:read".into());
        Ok(claims)
    }
    each_backend(ddl, |t| async move {
        let hash = kervan::auth::password::hash("correct horse")
            .await
            .expect("hash");
        t.exec("ALTER TABLE users ADD COLUMN password_hash VARCHAR(255)")
            .await;
        t.exec(&format!("INSERT INTO users (email, name, password_hash) VALUES ('ada@example.com', 'Ada', '{hash}')"))
            .await;
        let app = app(&t, |api| {
            let guard = Guard::jwt(JwtKeys::hs256(SECRET))
                .issuer("https://api.example.com")
                .audience(RESOURCE)
                .claims(scopes);
            let auth = api.auth("auth", guard);
            auth.users(LOGINS);
            auth.login();
            let users = api.resource("users", &users::TABLE);
            users
                .paginate(PerPage { default: 10, min: 1, max: 10 })
                .mcp(
                    McpTool::new("Lists users.")
                        .profile(STAFF)
                        .requires_scope("users:read"),
                );
            api.mcp_profiles(STAFF, []);
            api.mcp_auth(
                McpAuth::jwt(PUBLIC_URL, JwtKeys::hs256(SECRET), "https://api.example.com")
                    .authorization_server("https://auth.example.com"),
            );
        });
        let client = app.test_client();
        let login = client
            .post("/api/auth/login", json!({ "email": "ada@example.com", "password": "correct horse" }))
            .await;
        assert_eq!(login.status, 200, "[{}] {}", t.name, login.text);
        let jwt = login.body["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();

        let signed = client.with_header("authorization", &format!("Bearer {jwt}"));
        let r = signed.mcp_request(ENDPOINT, "tools/list", json!({})).await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let forged = client.with_header("authorization", &format!("Bearer {jwt}x"));
        assert_eq!(
            forged
                .mcp_request(ENDPOINT, "tools/list", json!({}))
                .await
                .status,
            401,
            "[{}]",
            t.name
        );
        t
    })
    .await;
}
