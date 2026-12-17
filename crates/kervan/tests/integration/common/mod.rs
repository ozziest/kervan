//! Shared test setup. Every integration test runs once per backend:
//! - SQLite: a fresh database file in a temp dir.
//! - Postgres: a fresh schema in the database at `KERVAN_TEST_POSTGRES_URL`
//!   (default `postgres://kervan:kervan@localhost:55432/kervan`, see docker-compose.yml).
//!
//! - MySQL (feature `mysql`): a fresh database at `KERVAN_TEST_MYSQL_URL`, when it is set
//!   (for example `mysql://root:kervan@127.0.0.1:53306/kervan`). MariaDB URLs work too.
//!
//! Postgres is required. Set `KERVAN_SKIP_POSTGRES=1` to run SQLite only (it is reported loudly).
#![allow(dead_code)]

pub mod schema;

use std::future::Future;
use std::str::FromStr;
use std::time::Duration;

use kervan::Database;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

pub const DEFAULT_PG_URL: &str = "postgres://kervan:kervan@localhost:55432/kervan";

pub struct TestDb {
    pub name: &'static str,
    pub db: Database,
    cleanup: Option<(sqlx::PgPool, String)>,
    #[cfg(feature = "mysql")]
    mysql_cleanup: Option<(sqlx::MySqlPool, String)>,
    _dir: Option<tempfile::TempDir>,
}

impl TestDb {
    /// Runs DDL statements separated by `;`.
    pub async fn exec(&self, sql: &str) {
        for statement in sql.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let result = match &self.db {
                Database::Sqlite(pool) => sqlx::raw_sql(sqlx::AssertSqlSafe(statement.to_string()))
                    .execute(pool)
                    .await
                    .map(|_| ()),
                Database::Postgres(pool) => sqlx::raw_sql(sqlx::AssertSqlSafe(statement.to_string()))
                    .execute(pool)
                    .await
                    .map(|_| ()),
                #[cfg(feature = "mysql")]
                Database::MySql(pool) => sqlx::raw_sql(sqlx::AssertSqlSafe(statement.to_string()))
                    .execute(pool)
                    .await
                    .map(|_| ()),
                #[allow(unreachable_patterns)]
                _ => unreachable!(),
            };
            if let Err(e) = result {
                panic!("[{}] DDL failed: {e}\n{statement}", self.name);
            }
        }
    }

    pub async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT COUNT(*) FROM {table}");
        match &self.db {
            Database::Sqlite(pool) => sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .fetch_one(pool)
                .await
                .unwrap_or(-1),
            Database::Postgres(pool) => sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .fetch_one(pool)
                .await
                .unwrap_or(-1),
            #[cfg(feature = "mysql")]
            Database::MySql(pool) => sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .fetch_one(pool)
                .await
                .unwrap_or(-1),
            #[allow(unreachable_patterns)]
            _ => unreachable!(),
        }
    }

    pub fn is_postgres(&self) -> bool {
        matches!(self.db, Database::Postgres(_))
    }

    pub fn is_mysql(&self) -> bool {
        self.name == "mysql"
    }

    async fn finish(self) {
        #[cfg(feature = "mysql")]
        if let Some((admin, database)) = &self.mysql_cleanup {
            if let Database::MySql(pool) = &self.db {
                pool.close().await;
            }
            let _ = sqlx::query(sqlx::AssertSqlSafe(format!("DROP DATABASE {database}")))
                .execute(admin)
                .await;
        }
        if let Some((admin, schema)) = &self.cleanup {
            self.db_close().await;
            let _ = sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
                .execute(admin)
                .await;
        }
    }

    async fn db_close(&self) {
        if let Database::Postgres(pool) = &self.db {
            pool.close().await;
        }
    }
}

pub async fn sqlite() -> TestDb {
    let dir = tempfile::tempdir().expect("temp dir");
    let url = format!("sqlite://{}", dir.path().join("test.db").display());
    let db = Database::connect(&url).await.expect("sqlite connect");
    TestDb {
        name: "sqlite",
        db,
        cleanup: None,
        #[cfg(feature = "mysql")]
        mysql_cleanup: None,
        _dir: Some(dir),
    }
}

async fn postgres() -> Option<TestDb> {
    if std::env::var("KERVAN_SKIP_POSTGRES").is_ok_and(|v| v == "1") {
        eprintln!("!!! KERVAN_SKIP_POSTGRES=1: Postgres tests are SKIPPED");
        return None;
    }
    let url = std::env::var("KERVAN_TEST_POSTGRES_URL").unwrap_or_else(|_| DEFAULT_PG_URL.to_string());
    let admin = PgPoolOptions::new().max_connections(2).connect(&url).await.unwrap_or_else(|e| {
        panic!("Postgres is required for integration tests ({url}): {e}\nstart it with `docker compose up -d`, or set KERVAN_SKIP_POSTGRES=1")
    });
    let schema = format!("kervan_t_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await
        .expect("create schema");
    let options = PgConnectOptions::from_str(&url)
        .expect("pg url")
        .options([("search_path", schema.as_str())]);
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
        .expect("pg connect");
    Some(TestDb {
        name: "postgres",
        db: Database::Postgres(pool),
        cleanup: Some((admin, schema)),
        #[cfg(feature = "mysql")]
        mysql_cleanup: None,
        _dir: None,
    })
}

#[cfg(feature = "mysql")]
async fn mysql() -> Option<TestDb> {
    let url = std::env::var("KERVAN_TEST_MYSQL_URL").ok()?;
    let admin = sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(1)
        .connect(&url.replacen("mariadb://", "mysql://", 1))
        .await
        .unwrap_or_else(|e| panic!("KERVAN_TEST_MYSQL_URL is set but MySQL is not reachable ({url}): {e}"));
    let database = format!("kervan_t_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {database}")))
        .execute(&admin)
        .await
        .expect("create database");
    let (base, _) = url.rsplit_once('/').expect("mysql url has a database");
    let db = Database::connect(&format!("{base}/{database}"))
        .await
        .expect("mysql connect");
    Some(TestDb { name: "mysql", db, cleanup: None, mysql_cleanup: Some((admin, database)), _dir: None })
}

#[cfg(not(feature = "mysql"))]
async fn mysql() -> Option<TestDb> {
    None
}

/// Runs `test` on SQLite, then on Postgres. `ddl` gets the backend name and returns its DDL.
pub async fn each_backend<F, Fut>(ddl: fn(&str) -> String, test: F)
where
    F: Fn(TestDb) -> Fut,
    Fut: Future<Output = TestDb>,
{
    let mut dbs = vec![sqlite().await];
    if let Some(pg) = postgres().await {
        dbs.push(pg);
    }
    if let Some(my) = mysql().await {
        dbs.push(my);
    }
    for db in dbs {
        db.exec(&ddl(db.name)).await;
        let db = test(db).await;
        db.finish().await;
    }
}

/// Waits until `check` is true (events run on their own tasks).
pub async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..200 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// Gives spawned events a moment, to assert that something did NOT happen.
pub async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// `{ field: [message, ..] }` of a validation error body.
pub fn messages(body: &serde_json::Value) -> serde_json::Value {
    by_field(body, "message")
}

/// `{ field: [code, ..] }` of a validation error body.
pub fn codes(body: &serde_json::Value) -> serde_json::Value {
    by_field(body, "code")
}

fn by_field(body: &serde_json::Value, key: &str) -> serde_json::Value {
    let Some(errors) = body["errors"].as_object() else { return serde_json::Value::Null };
    errors
        .iter()
        .map(|(field, list)| {
            let items = list
                .as_array()
                .map(|l| l.iter().map(|m| m[key].clone()).collect())
                .unwrap_or_default();
            (field.clone(), serde_json::Value::Array(items))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}
