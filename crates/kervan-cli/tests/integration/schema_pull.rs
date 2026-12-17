//! `kervan schema pull` reads SQLite and Postgres into the same generated code.

use std::process::ExitCode;

use kervan_cli::{codegen, commands, introspect};

const SQLITE_DDL: &str = "
    CREATE TABLE users (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        email VARCHAR(255) NOT NULL,
        age INT,
        score REAL,
        active BOOLEAN NOT NULL,
        bio TEXT,
        external_id UUID,
        settings JSON,
        avatar BLOB,
        created_at TIMESTAMP,
        birthday DATE,
        opens_at TIME
    );
    CREATE TABLE tags (id INTEGER PRIMARY KEY, label TEXT NOT NULL);
    CREATE TABLE no_key (name TEXT)";

const PG_DDL: &str = "
    CREATE TABLE users (
        id BIGSERIAL PRIMARY KEY,
        email VARCHAR(255) NOT NULL,
        age INT,
        score DOUBLE PRECISION,
        active BOOLEAN NOT NULL,
        bio TEXT,
        external_id UUID,
        settings JSONB,
        avatar BYTEA,
        created_at TIMESTAMPTZ,
        birthday DATE,
        opens_at TIME
    );
    CREATE TABLE tags (id BIGSERIAL PRIMARY KEY, label TEXT NOT NULL);
    CREATE TABLE no_key (name TEXT)";

async fn sqlite_url(dir: &tempfile::TempDir) -> String {
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("t.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.expect("sqlite");
    sqlx::raw_sql(SQLITE_DDL).execute(&pool).await.expect("ddl");
    pool.close().await;
    url
}

async fn pg_url() -> Option<(String, sqlx::PgPool, String)> {
    if std::env::var("KERVAN_SKIP_POSTGRES").is_ok_and(|v| v == "1") {
        eprintln!("!!! KERVAN_SKIP_POSTGRES=1: Postgres tests are SKIPPED");
        return None;
    }
    let base = std::env::var("KERVAN_TEST_POSTGRES_URL")
        .unwrap_or_else(|_| "postgres://kervan:kervan@localhost:55432/kervan".into());
    let admin = sqlx::PgPool::connect(&base)
        .await
        .expect("Postgres is required (docker compose up -d)");
    let schema = format!("kervan_cli_{}", uuid::Uuid::new_v4().simple());
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}; SET search_path TO {schema}; {PG_DDL}")))
        .execute(&admin)
        .await
        .expect("ddl");
    Some((format!("{base}?options=-c%20search_path%3D{schema}"), admin, schema))
}

#[tokio::test]
async fn both_backends_generate_the_same_code() {
    let dir = tempfile::tempdir().expect("tmp");
    let sqlite = introspect::read(&sqlite_url(&dir).await, &[])
        .await
        .expect("read sqlite");
    assert_eq!(sqlite.problems, ["no_key: skipped, it has no primary key (Kervan needs a single-column primary key)"]);
    let sqlite_files = codegen::generate(&sqlite.tables).expect("codegen");

    let users = &sqlite_files
        .iter()
        .find(|(n, _)| n == "users.rs")
        .expect("users.rs")
        .1;
    for line in [
        "pub const TABLE: Table = Table::new(\"users\", ID, &[",
        "pub const ID:          Column = Column::new(\"users\", \"id\", ColumnType::BigInt);",
        "pub const EMAIL:       Column = Column::new(\"users\", \"email\", ColumnType::Varchar(255));",
        "pub const AGE:         Column = Column::new(\"users\", \"age\", ColumnType::Integer).nullable();",
        "pub const ACTIVE:      Column = Column::new(\"users\", \"active\", ColumnType::Boolean);",
        "pub const CREATED_AT:  Column = Column::new(\"users\", \"created_at\", ColumnType::Timestamp).nullable();",
        "pub const BIRTHDAY:    Column = Column::new(\"users\", \"birthday\", ColumnType::Date).nullable();",
        "pub const OPENS_AT:    Column = Column::new(\"users\", \"opens_at\", ColumnType::Time).nullable();",
    ] {
        assert!(users.contains(line), "missing `{line}` in\n{users}");
    }

    if let Some((url, admin, schema)) = pg_url().await {
        let pg = introspect::read(&url, &[]).await.expect("read pg");
        assert_eq!(pg.problems, sqlite.problems);
        assert_eq!(codegen::generate(&pg.tables).expect("codegen"), sqlite_files, "same schema, same code");
        let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&admin)
            .await;
    }
}

#[tokio::test]
async fn pull_writes_and_check_detects_drift() {
    let dir = tempfile::tempdir().expect("tmp");
    let url = sqlite_url(&dir).await;
    let config = dir.path().join("kervan.toml");
    std::fs::write(&config, format!("[database]\nurl = \"{url}\"\n[schema]\nout = \"gen\"\nexclude = [\"no_key\"]\n"))
        .expect("toml");
    let args = ["--config", config.to_str().unwrap_or_default()];

    assert_eq!(commands::pull(&args).await, Ok(ExitCode::SUCCESS));
    let mut written: Vec<String> = std::fs::read_dir(dir.path().join("gen"))
        .expect("gen")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(written, ["mod.rs", "tags.rs", "users.rs"]);
    assert_eq!(commands::check(&args).await, Ok(ExitCode::SUCCESS));

    let pool = sqlx::SqlitePool::connect(&url).await.expect("sqlite");
    sqlx::raw_sql("ALTER TABLE tags ADD COLUMN color TEXT")
        .execute(&pool)
        .await
        .expect("alter");
    pool.close().await;
    assert_eq!(commands::check(&args).await, Ok(ExitCode::FAILURE), "drift is exit 1");

    std::fs::write(dir.path().join("gen/users.rs"), "// hand written").expect("write");
    let refused = commands::pull(&args).await.err().unwrap_or_default();
    assert!(refused.contains("was not generated by kervan; refusing to overwrite it"), "{refused}");
}

#[tokio::test]
async fn unsupported_types_stop_the_pull() {
    let dir = tempfile::tempdir().expect("tmp");
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("t.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.expect("sqlite");
    sqlx::raw_sql("CREATE TABLE prices (id INTEGER PRIMARY KEY, amount NUMERIC(10,2))")
        .execute(&pool)
        .await
        .expect("ddl");
    pool.close().await;
    let found = introspect::read(&url, &[]).await.expect("read");
    assert!(found.tables.is_empty());
    assert!(
        found.problems[0].starts_with("prices.amount: `NUMERIC(10,2)` is not supported on SQLite"),
        "{:?}",
        found.problems
    );
}

/// PostgreSQL enum types: the labels in their declared order, and the type name for the cast.
#[tokio::test]
async fn postgres_enum_types_become_enum_columns() {
    let Some((url, admin, schema)) = pg_url().await else { return };
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "SET search_path TO {schema};
         CREATE TYPE mood AS ENUM ('sad', 'happy', 'it''s ok');
         CREATE TABLE moods (id BIGSERIAL PRIMARY KEY, now mood NOT NULL)"
    )))
    .execute(&admin)
    .await
    .expect("ddl");
    let found = introspect::read(&url, &["users".into(), "tags".into(), "no_key".into()])
        .await
        .expect("read");
    let files = codegen::generate(&found.tables).expect("codegen");
    let moods = &files
        .iter()
        .find(|(n, _)| n == "moods.rs")
        .expect("moods.rs")
        .1;
    assert!(moods.contains("use kervan::schema::{Column, ColumnType, EnumType, Table};"), "{moods}");
    assert!(
        moods.contains(r#"ColumnType::Enum(&EnumType { type_name: "mood", values: &["sad", "happy", "it's ok"] })"#),
        "{moods}"
    );
    let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await;
}

#[cfg(feature = "mysql")]
mod mysql {
    use kervan_cli::{codegen, introspect};

    const DDL: &str = "
        CREATE TABLE users (
            id BIGINT AUTO_INCREMENT PRIMARY KEY,
            email VARCHAR(255) NOT NULL,
            age INT,
            score DOUBLE,
            active BOOLEAN NOT NULL,
            bio TEXT,
            settings JSON,
            avatar BLOB,
            created_at DATETIME(6),
            birthday DATE,
            opens_at TIME(6),
            mood ENUM('sad', 'happy', 'it''s ok') NOT NULL
        );
        CREATE TABLE tags (id BIGINT AUTO_INCREMENT PRIMARY KEY, label TEXT NOT NULL, user_id BIGINT,
                           FOREIGN KEY (user_id) REFERENCES users (id));
        CREATE TABLE no_key (name TEXT);
        CREATE TABLE odd (id BIGINT PRIMARY KEY, big BIGINT UNSIGNED, yr YEAR)";

    /// A fresh database on the `KERVAN_TEST_MYSQL_URL` server; `None` when it is not set.
    async fn mysql_url() -> Option<(String, sqlx::MySqlPool, String)> {
        let base = std::env::var("KERVAN_TEST_MYSQL_URL").ok()?;
        let admin = sqlx::MySqlPool::connect(&base).await.expect("MySQL");
        let database = format!("kervan_cli_{}", uuid::Uuid::new_v4().simple());
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {database}")))
            .execute(&admin)
            .await
            .expect("create");
        let (server, query) = base.split_once('?').unwrap_or((&base, ""));
        let (server, _) = server.rsplit_once('/').expect("url has a database");
        let url = format!("{server}/{database}?{query}");
        let pool = sqlx::MySqlPool::connect(&url).await.expect("connect");
        sqlx::raw_sql(DDL).execute(&pool).await.expect("ddl");
        pool.close().await;
        Some((url, admin, database))
    }

    #[tokio::test]
    async fn mysql_reads_types_keys_and_enums() {
        let Some((url, admin, database)) = mysql_url().await else {
            eprintln!("!!! KERVAN_TEST_MYSQL_URL is not set: MySQL schema pull is SKIPPED");
            return;
        };
        let found = introspect::read(&url, &[]).await.expect("read");
        let mut problems = found.problems.clone();
        problems.sort();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].starts_with("no_key: skipped"), "{problems:?}");
        assert!(problems[1].starts_with("odd.big: BIGINT UNSIGNED is not supported"), "{problems:?}");
        assert!(problems[2].starts_with("odd.yr: `year` is not supported"), "{problems:?}");

        let files = codegen::generate(&found.tables).expect("codegen");
        let users = &files
            .iter()
            .find(|(n, _)| n == "users.rs")
            .expect("users.rs")
            .1;
        for line in [
            "pub const ID:         Column = Column::new(\"users\", \"id\", ColumnType::BigInt);",
            "pub const EMAIL:      Column = Column::new(\"users\", \"email\", ColumnType::Varchar(255));",
            "pub const AGE:        Column = Column::new(\"users\", \"age\", ColumnType::Integer).nullable();",
            "pub const SCORE:      Column = Column::new(\"users\", \"score\", ColumnType::Real).nullable();",
            "pub const ACTIVE:     Column = Column::new(\"users\", \"active\", ColumnType::Boolean);",
            "pub const BIO:        Column = Column::new(\"users\", \"bio\", ColumnType::Text).nullable();",
            "pub const SETTINGS:   Column = Column::new(\"users\", \"settings\", ColumnType::Json).nullable();",
            "pub const AVATAR:     Column = Column::new(\"users\", \"avatar\", ColumnType::Blob).nullable();",
            "pub const CREATED_AT: Column = Column::new(\"users\", \"created_at\", ColumnType::Timestamp).nullable();",
            "pub const BIRTHDAY:   Column = Column::new(\"users\", \"birthday\", ColumnType::Date).nullable();",
            "pub const OPENS_AT:   Column = Column::new(\"users\", \"opens_at\", ColumnType::Time).nullable();",
            r#"pub const MOOD:       Column = Column::new("users", "mood", ColumnType::Enum(&EnumType { type_name: "", values: &["sad", "happy", "it's ok"] }));"#,
        ] {
            assert!(users.contains(line), "missing `{line}` in\n{users}");
        }

        let keys = introspect::read_foreign_keys(&url).await.expect("keys");
        assert_eq!(keys.len(), 1, "{keys:?}");
        assert_eq!(
            (keys[0].table.as_str(), keys[0].column.as_str(), keys[0].ref_table.as_str(), keys[0].ref_column.as_str()),
            ("tags", "user_id", "users", "id")
        );
        let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE {database}")))
            .execute(&admin)
            .await;
    }
}
