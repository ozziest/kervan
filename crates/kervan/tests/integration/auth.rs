//! Auth: sign-in routes, guards, stores and the build checks, on every backend.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::{TestDb, codes, each_backend, eventually};
use kervan::auth::{self, AuthUsers, Guard, Refresh, SessionTable, Store, TokenMail};
use kervan::prelude::*;
use kervan::testing::{TestClient, TestResponse};
use serde_json::json;

mod accounts {
    use kervan::prelude::*;
    pub const TABLE: Table = Table::new("accounts", ID, &[ID, EMAIL, NAME, PASSWORD_HASH, VERIFIED_AT]);
    pub const ID: Column = Column::new("accounts", "id", ColumnType::BigInt);
    pub const EMAIL: Column = Column::new("accounts", "email", ColumnType::Varchar(255));
    pub const NAME: Column = Column::new("accounts", "name", ColumnType::Varchar(50)).nullable();
    pub const PASSWORD_HASH: Column = Column::new("accounts", "password_hash", ColumnType::Varchar(255));
    pub const VERIFIED_AT: Column = Column::new("accounts", "verified_at", ColumnType::Timestamp).nullable();
}

mod sessions {
    use kervan::prelude::*;
    pub const TABLE: Table = Table::new(
        "auth_sessions",
        ID,
        &[ID, USER_ID, KIND, TOKEN_HASH, FAMILY, LABEL, CREATED_AT, EXPIRES_AT, USED_AT],
    );
    pub const ID: Column = Column::new("auth_sessions", "id", ColumnType::BigInt);
    pub const USER_ID: Column = Column::new("auth_sessions", "user_id", ColumnType::BigInt);
    pub const KIND: Column = Column::new("auth_sessions", "kind", ColumnType::Varchar(20));
    pub const TOKEN_HASH: Column = Column::new("auth_sessions", "token_hash", ColumnType::Varchar(64));
    pub const FAMILY: Column = Column::new("auth_sessions", "family", ColumnType::Varchar(64));
    pub const LABEL: Column = Column::new("auth_sessions", "label", ColumnType::Varchar(100)).nullable();
    pub const CREATED_AT: Column = Column::new("auth_sessions", "created_at", ColumnType::Timestamp);
    pub const EXPIRES_AT: Column = Column::new("auth_sessions", "expires_at", ColumnType::Timestamp).nullable();
    pub const USED_AT: Column = Column::new("auth_sessions", "used_at", ColumnType::Timestamp).nullable();
}

const USERS: AuthUsers = AuthUsers {
    table: &accounts::TABLE,
    login: accounts::EMAIL,
    password: accounts::PASSWORD_HASH,
    verified_at: Some(accounts::VERIFIED_AT),
};

const SESSIONS: SessionTable = SessionTable {
    table: &sessions::TABLE,
    user_id: sessions::USER_ID,
    kind: sessions::KIND,
    token_hash: sessions::TOKEN_HASH,
    family: sessions::FAMILY,
    label: sessions::LABEL,
    created_at: sessions::CREATED_AT,
    expires_at: sessions::EXPIRES_AT,
    used_at: sessions::USED_AT,
};

fn ddl(backend: &str) -> String {
    let (id, ts) = match backend {
        "postgres" => ("BIGSERIAL PRIMARY KEY", "TIMESTAMPTZ"),
        "mysql" => ("BIGINT AUTO_INCREMENT PRIMARY KEY", "DATETIME(6)"),
        _ => ("INTEGER PRIMARY KEY AUTOINCREMENT", "TIMESTAMP"),
    };
    format!(
        "CREATE TABLE accounts (id {id}, email VARCHAR(255) NOT NULL UNIQUE, name VARCHAR(50), \
           password_hash VARCHAR(255) NOT NULL, verified_at {ts} NULL);
         CREATE TABLE auth_sessions (id {id}, user_id BIGINT NOT NULL, kind VARCHAR(20) NOT NULL, \
           token_hash VARCHAR(64) NOT NULL UNIQUE, family VARCHAR(64) NOT NULL, label VARCHAR(100), \
           created_at {ts} NOT NULL, expires_at {ts} NULL, used_at {ts} NULL)"
    )
}

#[derive(Clone, Default)]
struct State {
    mails: Arc<Mutex<Vec<String>>>,
}

impl State {
    fn last_mail(&self) -> Option<String> {
        self.mails.lock().ok().and_then(|m| m.last().cloned())
    }
    fn mail_count(&self) -> usize {
        self.mails.lock().map(|m| m.len()).unwrap_or(0)
    }
}

async fn capture_mail(mail: TokenMail<State>) -> TaskResult {
    if let Ok(mut mails) = mail.state.mails.lock() {
        mails.push(mail.token.clone());
    }
    Ok(())
}

fn build(t: &TestDb, setup: impl FnOnce(&mut Api<State>)) -> (kervan::BuiltApp<State>, TestClient, State) {
    let state = State::default();
    let mut api = Api::new(AppConfig::default(), t.db.clone(), state.clone());
    api.prefix("/api");
    setup(&mut api);
    let app = api.build().unwrap_or_else(|e| panic!("build: {e:?}"));
    let client = app.test_client();
    (app, client, state)
}

/// A protected route to call once signed in.
fn protected(api: &mut Api<State>, name: &'static str) {
    let resource = api.resource("accounts", &accounts::TABLE);
    resource.show().middleware(auth::required(name));
}

/// `name=value` of the `Set-Cookie` header that sets `name`.
fn cookie(r: &TestResponse, name: &str) -> Option<String> {
    r.headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(&format!("{name}=")))
        .map(|v| v.split(';').next().unwrap_or_default().to_string())
}

fn credentials() -> Value {
    json!({ "email": "ada@example.com", "password": "correct horse" })
}

async fn register(client: &TestClient) -> TestResponse {
    let r = client
        .post("/api/auth/register", json!({ "email": "ada@example.com", "name": "Ada", "password": "correct horse" }))
        .await;
    assert_eq!(r.status, 201, "register: {}", r.text);
    r
}

fn cookie_auth(api: &mut Api<State>) {
    let guard = Guard::session_cookie("session", Store::table(SESSIONS))
        .insecure_cookies("tests run over plain http")
        .trusted_origins(["https://app.example.com"]);
    let auth = api.auth("auth", guard);
    auth.users(USERS);
    auth.register().fillable([accounts::NAME]);
    auth.login();
    auth.logout();
    auth.logout_everywhere();
    auth.me();
    auth.password_change();
    auth.sessions();
    auth.end_session();
    protected(api, "auth");
}

#[tokio::test]
async fn cookie_sessions_sign_in_and_out() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = build(&t, cookie_auth);
        let at = t.name;

        let r = register(&client).await;
        assert!(
            r.body.get("password_hash").is_none() && r.body["data"].get("password_hash").is_none(),
            "[{at}] {}",
            r.text
        );

        // Wrong password and unknown login: the same answer.
        let wrong = client
            .post("/api/auth/login", json!({ "email": "ada@example.com", "password": "nope nope" }))
            .await;
        let unknown = client
            .post("/api/auth/login", json!({ "email": "bob@example.com", "password": "nope nope" }))
            .await;
        assert_eq!((wrong.status, wrong.body["code"].as_str()), (401, Some("auth.invalid_credentials")), "[{at}]");
        assert_eq!(wrong.body, unknown.body, "[{at}]");

        let missing = client.post("/api/auth/login", json!({})).await;
        assert_eq!(missing.status, 400, "[{at}]");
        assert_eq!(codes(&missing.body), json!({ "email": ["required"], "password": ["required"] }), "[{at}]");

        assert_eq!(client.get("/api/auth/me").await.status, 401, "[{at}]");
        assert_eq!(client.get("/api/accounts/1").await.status, 401, "[{at}]");

        let login = client.post("/api/auth/login", credentials()).await;
        assert_eq!(login.status, 200, "[{at}] {}", login.text);
        let session = cookie(&login, "session").expect("session cookie");
        let set = login.header("set-cookie").unwrap_or_default();
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax"), "[{at}] {set}");
        assert_eq!(login.header("cache-control").as_deref(), Some("no-store"), "[{at}]");

        let me = client.with_header("cookie", &session);
        let r = me.get("/api/auth/me").await;
        assert_eq!(r.status, 200, "[{at}] {}", r.text);
        assert_eq!(r.body["email"], "ada@example.com", "[{at}]");
        assert!(r.body.get("password_hash").is_none(), "[{at}]");
        let shown = me.get("/api/accounts/1").await;
        assert_eq!(shown.status, 200, "[{at}]");
        assert_eq!(shown.body["email"], "ada@example.com", "[{at}] {}", shown.text);
        assert!(shown.body.get("password_hash").is_none(), "[{at}] the password column is never sent");

        // CSRF: a changing request from another site is refused; a trusted origin is fine.
        let evil = me.with_header("origin", "https://evil.example.com");
        let r = evil.post("/api/auth/logout", json!({})).await;
        assert_eq!((r.status, r.body["code"].as_str()), (403, Some("auth.csrf")), "[{at}]");
        let cross = me.with_header("sec-fetch-site", "cross-site");
        assert_eq!(cross.post("/api/auth/logout", json!({})).await.status, 403, "[{at}]");

        let trusted = me.with_header("origin", "https://app.example.com");
        let r = trusted.post("/api/auth/logout", json!({})).await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        assert!(
            r.header("set-cookie")
                .unwrap_or_default()
                .contains("Max-Age=0"),
            "[{at}]"
        );
        assert_eq!(me.get("/api/auth/me").await.status, 401, "[{at}]");
        t
    })
    .await;
}

#[tokio::test]
async fn register_refuses_taken_logins_and_weak_passwords() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = build(&t, cookie_auth);
        let at = t.name;
        register(&client).await;
        let r = client
            .post("/api/auth/register", json!({ "email": "ada@example.com", "password": "correct horse" }))
            .await;
        assert_eq!(r.status, 400, "[{at}]");
        assert_eq!(codes(&r.body), json!({ "email": ["taken"] }), "[{at}]");

        let r = client
            .post("/api/auth/register", json!({ "email": "bob@example.com", "password": "short" }))
            .await;
        assert_eq!(codes(&r.body), json!({ "password": ["min.chars"] }), "[{at}] {}", r.text);
        assert_eq!(t.count("accounts").await, 1, "[{at}]");
        t
    })
    .await;
}

#[tokio::test]
async fn password_change_and_sessions() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = build(&t, cookie_auth);
        let at = t.name;
        register(&client).await;
        let first = cookie(&client.post("/api/auth/login", credentials()).await, "session").expect("cookie");
        let second = cookie(&client.post("/api/auth/login", credentials()).await, "session").expect("cookie");
        let one = client.with_header("cookie", &first);
        let two = client.with_header("cookie", &second);

        let r = one.get("/api/auth/sessions").await;
        assert_eq!(r.status, 200, "[{at}] {}", r.text);
        let list = r.body["data"].as_array().cloned().unwrap_or_default();
        // Register signed in too.
        assert_eq!(list.len(), 3, "[{at}] {}", r.text);
        assert_eq!(list.iter().filter(|s| s["current"] == true).count(), 1, "[{at}]");

        let wrong = one
            .post("/api/auth/password/change", json!({ "current_password": "nope", "password": "battery staple" }))
            .await;
        assert_eq!(codes(&wrong.body), json!({ "current_password": ["current_password"] }), "[{at}] {}", wrong.text);

        let r = one
            .post(
                "/api/auth/password/change",
                json!({ "current_password": "correct horse", "password": "battery staple" }),
            )
            .await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        // The other session ended; this one goes on.
        assert_eq!(two.get("/api/auth/me").await.status, 401, "[{at}]");
        assert_eq!(one.get("/api/auth/me").await.status, 200, "[{at}]");
        assert_eq!(client.post("/api/auth/login", credentials()).await.status, 401, "[{at}]");

        let new = json!({ "email": "ada@example.com", "password": "battery staple" });
        let third = cookie(&client.post("/api/auth/login", new).await, "session").expect("cookie");
        let three = client.with_header("cookie", &third);
        let sessions = one.get("/api/auth/sessions").await.body["data"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let other = sessions
            .iter()
            .find(|s| s["current"] == false)
            .expect("the third session");
        let id = other["id"].as_str().unwrap_or_default();
        assert_eq!(one.delete(&format!("/api/auth/sessions/{id}")).await.status, 204, "[{at}]");
        assert_eq!(three.get("/api/auth/me").await.status, 401, "[{at}]");
        assert_eq!(one.delete("/api/auth/sessions/unknown").await.status, 404, "[{at}]");

        assert_eq!(one.post("/api/auth/logout-all", json!({})).await.status, 204, "[{at}]");
        assert_eq!(one.get("/api/auth/me").await.status, 401, "[{at}]");
        t
    })
    .await;
}

fn bearer_auth(api: &mut Api<State>) {
    let guard = Guard::bearer(Store::table(SESSIONS))
        .ttl(Duration::from_secs(600))
        .refresh(Refresh::rotating(Duration::from_secs(86_400)));
    let auth = api.auth("auth", guard);
    auth.users(USERS);
    auth.register().fillable([accounts::NAME]);
    auth.login();
    auth.refresh();
    auth.logout();
    auth.me();
    auth.password_forgot().send_with(capture_mail);
    auth.password_reset();
    protected(api, "auth");
}

#[tokio::test]
async fn bearer_tokens_rotate_and_a_reused_refresh_token_ends_the_sign_in() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = build(&t, bearer_auth);
        let at = t.name;
        register(&client).await;
        let login = client.post("/api/auth/login", credentials()).await;
        assert_eq!(login.status, 200, "[{at}] {}", login.text);
        assert_eq!(login.body["token_type"], "Bearer", "[{at}]");
        let access = login.body["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let refresh = login.body["refresh_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(!access.is_empty() && !refresh.is_empty(), "[{at}] {}", login.text);

        let r = client.get("/api/auth/me").await;
        assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"), "[{at}]");
        let signed = client.with_header("authorization", &format!("Bearer {access}"));
        assert_eq!(signed.get("/api/auth/me").await.status, 200, "[{at}]");
        // A cookie guard's CSRF check does not apply to bearer tokens.
        let foreign = signed.with_header("origin", "https://evil.example.com");
        assert_eq!(foreign.get("/api/accounts/1").await.status, 200, "[{at}]");

        let rotated = client
            .post("/api/auth/refresh", json!({ "refresh_token": refresh }))
            .await;
        assert_eq!(rotated.status, 200, "[{at}] {}", rotated.text);
        let access2 = rotated.body["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let refresh2 = rotated.body["refresh_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert_ne!(refresh, refresh2, "[{at}]");
        let signed2 = client.with_header("authorization", &format!("Bearer {access2}"));
        assert_eq!(signed2.get("/api/auth/me").await.status, 200, "[{at}]");

        // The old refresh token comes back: someone copied it. The whole sign-in ends.
        let reused = client
            .post("/api/auth/refresh", json!({ "refresh_token": refresh }))
            .await;
        assert_eq!(
            (reused.status, reused.body["code"].as_str()),
            (401, Some("auth.refresh_reused")),
            "[{at}] {}",
            reused.text
        );
        assert_eq!(signed2.get("/api/auth/me").await.status, 401, "[{at}]");
        let after = client
            .post("/api/auth/refresh", json!({ "refresh_token": refresh2 }))
            .await;
        assert_eq!(after.status, 401, "[{at}]");

        let junk = client
            .post("/api/auth/refresh", json!({ "refresh_token": "kvr_nothing" }))
            .await;
        assert_eq!(junk.status, 401, "[{at}]");
        t
    })
    .await;
}

#[tokio::test]
async fn forgotten_passwords_are_reset_once() {
    each_backend(ddl, |t| async move {
        let (_, client, state) = build(&t, bearer_auth);
        let at = t.name;
        register(&client).await;

        // Unknown addresses get the same answer and no mail.
        let r = client
            .post("/api/auth/password/forgot", json!({ "email": "bob@example.com" }))
            .await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        crate::common::settle().await;
        assert_eq!(state.mail_count(), 0, "[{at}]");

        let r = client
            .post("/api/auth/password/forgot", json!({ "email": "ada@example.com" }))
            .await;
        assert_eq!(r.status, 204, "[{at}]");
        eventually("the reset mail", || state.mail_count() == 1).await;
        let token = state.last_mail().unwrap_or_default();

        let weak = client
            .post("/api/auth/password/reset", json!({ "token": token, "password": "x" }))
            .await;
        assert_eq!(weak.status, 400, "[{at}]");
        let r = client
            .post("/api/auth/password/reset", json!({ "token": token, "password": "battery staple" }))
            .await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        let again = client
            .post("/api/auth/password/reset", json!({ "token": token, "password": "battery staple" }))
            .await;
        assert_eq!(again.status, 400, "[{at}] {}", again.text);

        let new = json!({ "email": "ada@example.com", "password": "battery staple" });
        assert_eq!(client.post("/api/auth/login", new).await.status, 200, "[{at}]");
        t
    })
    .await;
}

#[tokio::test]
async fn unverified_users_cannot_sign_in_until_they_verify() {
    each_backend(ddl, |t| async move {
        let (_, client, state) = build(&t, |api| {
            let auth = api.auth("auth", Guard::bearer(Store::table(SESSIONS)));
            auth.users(USERS);
            auth.register();
            auth.login().require_verified();
            auth.send_verification_email().send_with(capture_mail);
            auth.verify_email();
        });
        let at = t.name;
        let registered = register(&client).await;
        let access = registered.body["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let r = client.post("/api/auth/login", credentials()).await;
        assert_eq!((r.status, r.body["code"].as_str()), (403, Some("auth.unverified")), "[{at}] {}", r.text);

        let signed = client.with_header("authorization", &format!("Bearer {access}"));
        let r = signed.post("/api/auth/email/send", json!({})).await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        eventually("the verification mail", || state.mail_count() == 1).await;
        let token = state.last_mail().unwrap_or_default();
        let r = client
            .post("/api/auth/email/verify", json!({ "token": token }))
            .await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        assert_eq!(client.post("/api/auth/login", credentials()).await.status, 200, "[{at}]");
        t
    })
    .await;
}

#[tokio::test]
async fn api_keys_next_to_a_sign_in() {
    each_backend(ddl, |t| async move {
        let (_, client, _) = build(&t, |api| {
            let auth = api.auth("auth", Guard::bearer(Store::memory()));
            auth.users(USERS);
            auth.register();
            auth.login();
            let keys = api.auth("keys", Guard::api_key("x-api-key", Store::table(SESSIONS)));
            keys.users(USERS);
            keys.create_key().middleware(auth::required("auth"));
            keys.keys().middleware(auth::required("auth"));
            keys.delete_key().middleware(auth::required("auth"));
            let resource = api.resource("accounts", &accounts::TABLE);
            resource
                .show()
                .middleware(auth::required_any(["auth", "keys"]));
        });
        let at = t.name;
        register(&client).await;
        let access = client.post("/api/auth/login", credentials()).await.body["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let signed = client.with_header("authorization", &format!("Bearer {access}"));

        let created = signed
            .post("/api/keys/keys", json!({ "label": "ci" }))
            .await;
        assert_eq!(created.status, 201, "[{at}] {}", created.text);
        let key = created.body["key"].as_str().unwrap_or_default().to_string();
        assert!(key.starts_with("kvk_"), "[{at}] {key}");
        let id = created.body["id"].as_str().unwrap_or_default().to_string();

        let listed = signed.get("/api/keys/keys").await;
        assert_eq!(listed.body["data"][0]["label"], "ci", "[{at}] {}", listed.text);
        assert!(listed.body["data"][0].get("key").is_none(), "[{at}]");

        let with_key = client.with_header("x-api-key", &key);
        assert_eq!(with_key.get("/api/accounts/1").await.status, 200, "[{at}]");
        assert_eq!(signed.get("/api/accounts/1").await.status, 200, "[{at}]");
        assert_eq!(client.get("/api/accounts/1").await.status, 401, "[{at}]");

        assert_eq!(signed.delete(&format!("/api/keys/keys/{id}")).await.status, 204, "[{at}]");
        assert_eq!(with_key.get("/api/accounts/1").await.status, 401, "[{at}]");
        t
    })
    .await;
}

#[tokio::test]
async fn the_openapi_document_names_the_security_schemes() {
    each_backend(ddl, |t| async move {
        let (app, _, _) = build(&t, cookie_auth);
        let doc = app.openapi();
        let schemes = &doc["components"]["securitySchemes"];
        assert_eq!(schemes["auth"]["type"], "apiKey", "{doc}");
        assert_eq!(schemes["auth"]["in"], "cookie", "{doc}");
        let show = &doc["paths"]["/api/accounts/{id}"]["get"];
        assert_eq!(show["security"], json!([{ "auth": [] }]), "{show}");
        assert!(show["responses"].get("401").is_some(), "{show}");
        assert!(doc["paths"].get("/api/auth/login").is_some(), "{doc}");
        // The schema keeps the table's name: the password column is left out, not "hidden".
        let row = &doc["components"]["schemas"]["accounts"]["properties"];
        assert!(row.get("email").is_some() && row.get("password_hash").is_none(), "{row}");
        t
    })
    .await;
}

#[cfg(feature = "jwt")]
#[tokio::test]
async fn jwt_access_tokens_with_a_refresh_cookie() {
    use kervan::auth::JwtKeys;
    each_backend(ddl, |t| async move {
        let (_, client, _) = build(&t, |api| {
            let guard = Guard::jwt(JwtKeys::hs256("a test secret that is long enough to sign with"))
                .issuer("kervan-tests")
                .refresh(Refresh::rotating(Duration::from_secs(3600)).in_cookie("refresh"))
                .store(Store::table(SESSIONS))
                .insecure_cookies("tests run over plain http")
                .trusted_origins(["https://app.example.com"]);
            let auth = api.auth("auth", guard);
            auth.users(USERS);
            auth.register();
            auth.login();
            auth.refresh();
            auth.me();
            protected(api, "auth");
        });
        let at = t.name;
        register(&client).await;
        let login = client.post("/api/auth/login", credentials()).await;
        assert_eq!(login.status, 200, "[{at}] {}", login.text);
        let jwt = login.body["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert_eq!(jwt.matches('.').count(), 2, "[{at}] {jwt}");
        assert!(login.body.get("refresh_token").is_none(), "[{at}] the refresh token is in the cookie");
        let refresh = cookie(&login, "refresh").expect("refresh cookie");

        let signed = client.with_header("authorization", &format!("Bearer {jwt}"));
        assert_eq!(signed.get("/api/accounts/1").await.status, 200, "[{at}]");
        let tampered = client.with_header("authorization", &format!("Bearer {jwt}x"));
        assert_eq!(tampered.get("/api/accounts/1").await.status, 401, "[{at}]");

        let r = client
            .with_header("cookie", &refresh)
            .post("/api/auth/refresh", json!({}))
            .await;
        assert_eq!(r.status, 200, "[{at}] {}", r.text);
        assert!(cookie(&r, "refresh").is_some_and(|c| c != refresh), "[{at}]");
        t
    })
    .await;
}

#[tokio::test]
async fn build_refuses_unsafe_or_impossible_auth_settings() {
    let result = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), State::default());
        api.prefix("/api");
        // E070 (name), E072 (cookie without CSRF protection).
        let auth = api.auth("Auth", Guard::session_cookie("session", Store::memory()));
        auth.users(USERS);
        auth.login();
        // E030 (twice), E075 (keys on a bearer guard; refresh without refresh tokens).
        let auth = api.auth("auth", Guard::bearer(Store::memory()));
        auth.users(USERS);
        auth.login();
        auth.login();
        auth.create_key();
        auth.refresh();
        // E074: the login column is not text.
        let wrong = AuthUsers { login: accounts::VERIFIED_AT, ..USERS };
        let auth = api.auth("other", Guard::bearer(Store::memory()));
        auth.users(wrong);
        auth.login();
        // E071: no auth has this name. E076: the password column is fillable.
        let resource = api.resource("accounts", &accounts::TABLE);
        resource.show().middleware(auth::required("nobody"));
        resource
            .patch()
            .fillable([accounts::NAME, accounts::PASSWORD_HASH]);
        api.build()
    };
    let errors = result.err().expect("build must fail");
    let mut found = errors.codes();
    found.sort_unstable();
    found.dedup();
    assert_eq!(
        found,
        ["KERVAN-E030", "KERVAN-E070", "KERVAN-E071", "KERVAN-E072", "KERVAN-E074", "KERVAN-E075", "KERVAN-E076"],
        "{errors:?}"
    );
}

#[cfg(feature = "jwt")]
#[tokio::test]
async fn build_refuses_a_short_jwt_secret() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), State::default());
    let auth = api.auth("auth", Guard::jwt(kervan::auth::JwtKeys::hs256("short")));
    auth.users(USERS);
    auth.login();
    let errors = api.build().err().expect("build must fail");
    assert_eq!(errors.codes(), ["KERVAN-E073", "KERVAN-E075"], "{errors:?}");
}

#[cfg(feature = "redis")]
#[tokio::test]
async fn redis_keeps_sessions_and_rotates_refresh_tokens() {
    let Ok(url) = std::env::var("KERVAN_TEST_REDIS_URL") else {
        eprintln!("!!! KERVAN_TEST_REDIS_URL is not set: the Redis auth test is SKIPPED");
        return;
    };
    let namespace: &'static str = Box::leak(format!("kervan-test-auth-{}", uuid::Uuid::new_v4()).into_boxed_str());
    let redis = kervan::RedisStore::connect(&url)
        .await
        .expect("connect to Redis")
        .namespace(namespace);
    each_backend(ddl, |t| {
        let redis = redis.clone();
        async move {
            let (_, client, _) = build(&t, |api| {
                let guard = Guard::bearer(Store::redis(redis)).refresh(Refresh::rotating(Duration::from_secs(3600)));
                let auth = api.auth("auth", guard);
                auth.users(USERS);
                auth.register();
                auth.login();
                auth.refresh();
                auth.logout();
                auth.me();
            });
            let at = t.name;
            register(&client).await;
            let login = client.post("/api/auth/login", credentials()).await;
            let access = login.body["access_token"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let refresh = login.body["refresh_token"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let signed = client.with_header("authorization", &format!("Bearer {access}"));
            assert_eq!(signed.get("/api/auth/me").await.status, 200, "[{at}]");

            let rotated = client
                .post("/api/auth/refresh", json!({ "refresh_token": refresh }))
                .await;
            assert_eq!(rotated.status, 200, "[{at}] {}", rotated.text);
            let reused = client
                .post("/api/auth/refresh", json!({ "refresh_token": refresh }))
                .await;
            assert_eq!(reused.body["code"], "auth.refresh_reused", "[{at}] {}", reused.text);
            let access2 = rotated.body["access_token"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let signed2 = client.with_header("authorization", &format!("Bearer {access2}"));
            assert_eq!(signed2.get("/api/auth/me").await.status, 401, "[{at}]");
            assert_eq!(signed.get("/api/auth/me").await.status, 401, "[{at}] the reuse ended every token");
            assert_eq!(t.count("auth_sessions").await, 0, "[{at}] Redis keeps them, not the table");
            t
        }
    })
    .await;
}
