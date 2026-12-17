//! Runs each golden test on SQLite and on Postgres (see docker-compose.yml), after the real
//! migrations. `KERVAN_SKIP_POSTGRES=1` skips Postgres (reported loudly). With the `mysql`
//! feature and `KERVAN_TEST_MYSQL_URL` set, on MySQL / MariaDB too (a fresh database each time).
#![allow(dead_code)]

use std::future::Future;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use golden::app::AppState;
use golden::services::Mailer;
use kervan::testing::TestClient;
use kervan::{AppConfig, Database};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

pub const ADMIN_TOKEN: &str = "test-admin-token";

pub struct Env {
    pub backend: &'static str,
    pub db: Database,
    pub client: TestClient,
    /// `client` plus `Authorization: Bearer <ADMIN_TOKEN>` (for DELETE).
    pub admin: TestClient,
    pub mailer: Arc<Mailer>,
    /// The database URL (to inspect the same database with other tools).
    pub url: String,
    /// The app itself, for `search_settled()`.
    pub app: Arc<kervan::BuiltApp<AppState>>,
    /// The search engine the app uses (in this process).
    pub search: Arc<kervan::search::MemoryEngine>,
    /// Where this app's `POST /api/uploads` writes.
    pub upload_dir: std::path::PathBuf,
}

pub async fn each_backend<F, Fut>(test: F)
where
    F: Fn(Env) -> Fut,
    Fut: Future<Output = ()>,
{
    let dir = tempfile::tempdir().expect("tmp");
    let sqlite_url = format!("sqlite://{}", dir.path().join("golden.db").display());
    let sqlite = Database::connect(&sqlite_url).await.expect("sqlite");
    run("sqlite", sqlite, sqlite_url, &test).await;
    #[cfg(feature = "mysql")]
    mysql(&test).await;

    if std::env::var("KERVAN_SKIP_POSTGRES").is_ok_and(|v| v == "1") {
        eprintln!("!!! KERVAN_SKIP_POSTGRES=1: Postgres tests are SKIPPED");
        return;
    }
    let base = std::env::var("KERVAN_TEST_POSTGRES_URL")
        .unwrap_or_else(|_| "postgres://kervan:kervan@localhost:55432/kervan".into());
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&base)
        .await
        .expect("Postgres is required (docker compose up -d)");
    let schema = format!("kervan_golden_{}", uuid::Uuid::new_v4().simple());
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await
        .expect("schema");
    let options = PgConnectOptions::from_str(&base)
        .expect("url")
        .options([("search_path", schema.as_str())]);
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
        .expect("pg");
    let url = format!("{base}?options=-c%20search_path%3D{schema}");
    run("postgres", Database::Postgres(pool.clone()), url, &test).await;
    pool.close().await;
    let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await;
}

#[cfg(feature = "mysql")]
async fn mysql<F, Fut>(test: &F)
where
    F: Fn(Env) -> Fut,
    Fut: Future<Output = ()>,
{
    let Ok(base) = std::env::var("KERVAN_TEST_MYSQL_URL") else { return };
    let admin = sqlx::MySqlPool::connect(&base.replacen("mariadb://", "mysql://", 1))
        .await
        .expect("KERVAN_TEST_MYSQL_URL is set but MySQL is not reachable");
    let database = format!("kervan_golden_{}", uuid::Uuid::new_v4().simple());
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {database}")))
        .execute(&admin)
        .await
        .expect("database");
    let (server, query) = base.split_once('?').unwrap_or((&base, ""));
    let (server, _) = server.rsplit_once('/').expect("the url names a database");
    let url = format!("{server}/{database}?{query}");
    let db = Database::connect(&url).await.expect("mysql");
    run("mysql", db.clone(), url, test).await;
    if let Database::MySql(pool) = db {
        pool.close().await;
    }
    let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE {database}")))
        .execute(&admin)
        .await;
}

async fn run<F, Fut>(backend: &'static str, db: Database, url: String, test: &F)
where
    F: Fn(Env) -> Fut,
    Fut: Future<Output = ()>,
{
    golden::migrate::migrations(&db)
        .run(&db)
        .await
        .expect("migrate");
    let mailer = Arc::new(Mailer::new());
    let upload_dir = upload_dir();
    let state = AppState::new(Arc::clone(&mailer), ADMIN_TOKEN.to_string(), upload_dir.clone());
    let search = Arc::new(kervan::search::MemoryEngine::new());
    let app = golden::build(AppConfig::default(), db.clone(), state, search.clone()).expect("build");
    let client = app.test_client();
    let admin = client.with_header("authorization", &format!("Bearer {ADMIN_TOKEN}"));
    let app = Arc::new(app);
    test(Env { backend, db, client, admin, mailer, url, app, search, upload_dir }).await;
}

/// Waits for something an event does on its own task.
pub async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..200 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// A fresh directory for `routes::upload` (under the system temp dir; one per app).
pub fn upload_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("golden-uploads-{}", uuid::Uuid::new_v4().simple()))
}

/// A user who registered and signed in with a session cookie: their client and their id.
pub async fn signed_in(env: &Env, email: &str) -> (TestClient, i64) {
    let web = env.client.with_header("origin", "http://localhost:5173");
    let account = serde_json::json!({ "email": email, "name": "Someone", "password": "correct horse battery" });
    let registered = web.post("/api/auth/register", account).await;
    assert_eq!(registered.status, 201, "{}", registered.text);
    let login = web
        .post("/api/auth/login", serde_json::json!({ "email": email, "password": "correct horse battery" }))
        .await;
    let cookie = login
        .headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("session="))
        .and_then(|v| v.split(';').next())
        .unwrap_or_default()
        .to_string();
    let client = web.with_header("cookie", &cookie);
    let id = client.get("/api/auth/me").await.body["id"]
        .as_i64()
        .unwrap_or_default();
    (client, id)
}
