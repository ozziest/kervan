//! `kervan relations suggest` reads the same foreign keys from SQLite and Postgres.

use kervan_cli::introspect::{ForeignKey, read_foreign_keys};
use kervan_cli::relations::suggest;

const DDL: &str = "
    CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users, title TEXT);
    CREATE TABLE comments (id INTEGER PRIMARY KEY, post_id INTEGER NOT NULL REFERENCES posts (id));
    CREATE TABLE pairs (a INTEGER, b INTEGER, PRIMARY KEY (a, b));
    CREATE TABLE links (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER, FOREIGN KEY (a, b) REFERENCES pairs (a, b))";

fn expected() -> Vec<ForeignKey> {
    let key = |t: &str, c: &str, rt: &str, rc: &str| ForeignKey {
        table: t.into(),
        column: c.into(),
        ref_table: rt.into(),
        ref_column: rc.into(),
    };
    vec![key("comments", "post_id", "posts", "id"), key("posts", "user_id", "users", "id")]
}

#[tokio::test]
async fn reads_single_column_foreign_keys_on_both_backends() {
    let dir = tempfile::tempdir().expect("tmp");
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("t.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.expect("sqlite");
    sqlx::raw_sql(DDL).execute(&pool).await.expect("ddl");
    pool.close().await;
    let sqlite = read_foreign_keys(&url).await.expect("sqlite keys");
    assert_eq!(sqlite, expected(), "`REFERENCES users` resolves to its key; the two-column key is skipped");
    assert!(suggest(&sqlite).contains("Relation::has_many(\"comments\", posts::ID, comments::POST_ID)"));

    if std::env::var("KERVAN_SKIP_POSTGRES").is_ok_and(|v| v == "1") {
        eprintln!("!!! KERVAN_SKIP_POSTGRES=1: Postgres tests are SKIPPED");
        return;
    }
    let base = std::env::var("KERVAN_TEST_POSTGRES_URL")
        .unwrap_or_else(|_| "postgres://kervan:kervan@localhost:55432/kervan".into());
    let admin = sqlx::PgPool::connect(&base)
        .await
        .expect("Postgres is required (docker compose up -d)");
    let schema = format!("kervan_cli_{}", uuid::Uuid::new_v4().simple());
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; {DDL}")))
        .execute(&admin)
        .await
        .expect("ddl");
    let pg = read_foreign_keys(&format!("{base}?options=-c%20search_path%3D{schema}"))
        .await
        .expect("pg keys");
    let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await;
    assert_eq!(pg, expected(), "same keys on Postgres");
}
