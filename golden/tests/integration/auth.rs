//! Sign-in (`src/auth.rs`): a browser session, the mail links, and API keys.

use kervan::serde_json::{Value, json};
use kervan::testing::{TestClient, TestResponse};

use crate::common::{each_backend, eventually};

const WEB_APP: &str = "http://localhost:5173";

/// `session=..` of a sign-in, for the `Cookie` header.
fn session(r: &TestResponse) -> String {
    r.headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("session="))
        .and_then(|v| v.split(';').next())
        .unwrap_or_default()
        .to_string()
}

/// The browser: its cookie, and the `Origin` every request from the web app has.
fn browser(client: &TestClient, r: &TestResponse) -> TestClient {
    client
        .with_header("cookie", &session(r))
        .with_header("origin", WEB_APP)
}

fn ada() -> Value {
    json!({ "email": "ada@example.com", "name": "Ada", "password": "correct horse battery" })
}

#[tokio::test]
async fn sign_up_sign_in_and_the_password_is_never_shown() {
    each_backend(|env| async move {
        let at = env.backend;
        let web = env.client.with_header("origin", WEB_APP);
        let r = web.post("/api/auth/register", ada()).await;
        assert_eq!(r.status, 201, "[{at}] {}", r.text);
        eventually("the welcome mail", || env.mailer.sent() == ["ada@example.com"]).await;

        let login = web
            .post("/api/auth/login", json!({ "email": "ada@example.com", "password": "correct horse battery" }))
            .await;
        assert_eq!(login.status, 200, "[{at}] {}", login.text);
        let me = browser(&env.client, &login);
        let r = me.get("/api/auth/me").await;
        assert_eq!(r.body["display_name"], "Ada", "[{at}] {}", r.text);
        assert!(r.body.get("password_hash").is_none(), "[{at}]");

        let id = r.body["id"].as_i64().unwrap_or_default();
        let r = env.client.get(&format!("/api/users/{id}")).await;
        assert_eq!(r.status, 200, "[{at}]");
        assert!(r.body.get("password_hash").is_none(), "[{at}] {}", r.text);

        let r = me.get("/api/whoami").await;
        assert_eq!(r.body, json!({ "user_id": id, "auth": "auth" }), "[{at}]");
        assert_eq!(env.client.get("/api/whoami").await.status, 401, "[{at}]");

        let other_site = env
            .client
            .with_header("cookie", &session(&login))
            .with_header("origin", "https://evil.example");
        assert_eq!(other_site.post("/api/auth/logout", json!({})).await.status, 403, "[{at}]");
        assert_eq!(me.post("/api/auth/logout", json!({})).await.status, 204, "[{at}]");
        assert_eq!(me.get("/api/auth/me").await.status, 401, "[{at}]");
    })
    .await;
}

#[tokio::test]
async fn a_forgotten_password_is_reset_from_the_mailed_link() {
    each_backend(|env| async move {
        let at = env.backend;
        let web = env.client.with_header("origin", WEB_APP);
        web.post("/api/auth/register", ada()).await;
        let r = web
            .post("/api/auth/password/forgot", json!({ "email": "ada@example.com" }))
            .await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        eventually("the reset link", || !env.mailer.links().is_empty()).await;
        let (to, token) = env.mailer.links().remove(0);
        assert_eq!(to, "ada@example.com", "[{at}]");

        let r = web
            .post("/api/auth/password/reset", json!({ "token": token, "password": "a brand new secret" }))
            .await;
        assert_eq!(r.status, 204, "[{at}] {}", r.text);
        let r = web
            .post("/api/auth/login", json!({ "email": "ada@example.com", "password": "a brand new secret" }))
            .await;
        assert_eq!(r.status, 200, "[{at}] {}", r.text);
    })
    .await;
}

#[tokio::test]
async fn a_signed_in_user_makes_an_api_key_for_scripts() {
    each_backend(|env| async move {
        let at = env.backend;
        let web = env.client.with_header("origin", WEB_APP);
        let registered = web.post("/api/auth/register", ada()).await;
        let me = browser(&env.client, &registered);
        let r = me
            .post("/api/keys/keys", json!({ "label": "backup script" }))
            .await;
        assert_eq!(r.status, 201, "[{at}] {}", r.text);
        let key = r.body["key"].as_str().unwrap_or_default().to_string();

        let script = env.client.with_header("x-api-key", &key);
        let r = script.get("/api/whoami").await;
        assert_eq!(r.body["auth"], "keys", "[{at}] {}", r.text);
        // A key cannot make more keys: those routes want the browser session.
        assert_eq!(script.post("/api/keys/keys", json!({})).await.status, 401, "[{at}]");
    })
    .await;
}
