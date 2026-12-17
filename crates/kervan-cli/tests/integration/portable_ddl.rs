//! The column table of llm/schema.md ("Migrations for several databases"), checked on real databases: what
//! `kervan schema pull` reads from each row of the column table on each backend, and every rule
//! about keys, indexes and `ALTER TABLE` the section states.

use kervan::schema::ColumnType;
use kervan_cli::introspect;

struct Row {
    ty: ColumnType,
    primary_key: bool,
    ddl: [String; 3],
}

/// The rows between the `portable-ddl` markers of llm/schema.md (the same parser as the runtime test in
/// `crates/kervan/tests/integration/portable_ddl.rs`).
fn rows() -> Vec<Row> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../llm/schema.md");
    let text = std::fs::read_to_string(&path).expect("llm/schema.md");
    let start = text
        .find("<!-- portable-ddl:start -->")
        .expect("start marker");
    let end = text.find("<!-- portable-ddl:end -->").expect("end marker");
    let code = |cell: &str| cell.split('`').nth(1).map(str::to_string);
    text[start..end]
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            let ty = match code(cells[0]).expect("type").as_str() {
                "Integer" => ColumnType::Integer,
                "BigInt" => ColumnType::BigInt,
                "Real" => ColumnType::Real,
                "Boolean" => ColumnType::Boolean,
                "Text" => ColumnType::Text,
                "Timestamp" => ColumnType::Timestamp,
                "Date" => ColumnType::Date,
                "Time" => ColumnType::Time,
                "Uuid" => ColumnType::Uuid,
                "Numeric" => ColumnType::Numeric,
                "Json" => ColumnType::Json,
                "Blob" => ColumnType::Blob,
                other => ColumnType::Varchar(
                    other
                        .strip_prefix("Varchar(")
                        .and_then(|n| n.strip_suffix(')'))
                        .and_then(|n| n.parse().ok())
                        .unwrap_or_else(|| panic!("llm/schema.md portable-ddl: unknown type `{other}`")),
                ),
            };
            let ddl = |i: usize| code(cells[i]).unwrap_or_else(|| panic!("llm/schema.md portable-ddl: `{line}`"));
            Row { ty, primary_key: cells[0].contains("primary key"), ddl: [ddl(1), ddl(2), ddl(3)] }
        })
        .collect()
}

/// One database of each kind, empty, with a way to run SQL on it.
enum Db {
    Sqlite(sqlx::SqlitePool, String, tempfile::TempDir),
    Postgres(sqlx::PgPool, String, String),
    #[cfg(feature = "mysql")]
    MySql(sqlx::MySqlPool, String, String),
}

impl Db {
    fn index(&self) -> usize {
        match self {
            Db::Postgres(..) => 0,
            #[cfg(feature = "mysql")]
            Db::MySql(..) => 1,
            Db::Sqlite(..) => 2,
        }
    }

    fn name(&self) -> &'static str {
        ["postgres", "mysql", "sqlite"][self.index()]
    }

    fn url(&self) -> &str {
        match self {
            Db::Sqlite(_, url, _) | Db::Postgres(_, url, _) => url,
            #[cfg(feature = "mysql")]
            Db::MySql(_, url, _) => url,
        }
    }

    async fn run(&self, sql: &str) -> Result<(), String> {
        let sql = sqlx::AssertSqlSafe(sql.to_string());
        let done = match self {
            Db::Sqlite(pool, ..) => sqlx::raw_sql(sql).execute(pool).await.map(drop),
            Db::Postgres(pool, ..) => sqlx::raw_sql(sql).execute(pool).await.map(drop),
            #[cfg(feature = "mysql")]
            Db::MySql(pool, ..) => sqlx::raw_sql(sql).execute(pool).await.map(drop),
        };
        done.map_err(|e| e.to_string())
    }

    /// Drops the PostgreSQL schema or MySQL database (SQLite's file goes with its directory).
    async fn finish(self) {
        let drop = match &self {
            Db::Postgres(_, _, schema) => format!("DROP SCHEMA {schema} CASCADE"),
            #[cfg(feature = "mysql")]
            Db::MySql(_, _, database) => format!("DROP DATABASE {database}"),
            Db::Sqlite(_, _, dir) => return drop(dir.path().to_path_buf()),
        };
        let _ = self.run(&drop).await;
    }

    async fn ok(&self, sql: &str) {
        if let Err(e) = self.run(sql).await {
            panic!("[{}] `{sql}` failed: {e}", self.name());
        }
    }
}

async fn databases() -> Vec<Db> {
    let mut dbs = Vec::new();
    let dir = tempfile::tempdir().expect("tmp");
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("t.db").display());
    // One connection, as the other backends: every statement sees the schema the last one left.
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .expect("sqlite");
    dbs.push(Db::Sqlite(pool, url, dir));

    if std::env::var("KERVAN_SKIP_POSTGRES").is_ok_and(|v| v == "1") {
        eprintln!("!!! KERVAN_SKIP_POSTGRES=1: Postgres tests are SKIPPED");
    } else {
        let base = std::env::var("KERVAN_TEST_POSTGRES_URL")
            .unwrap_or_else(|_| "postgres://kervan:kervan@localhost:55432/kervan".into());
        let admin = sqlx::PgPool::connect(&base)
            .await
            .expect("Postgres is required (docker compose up -d)");
        let schema = format!("kervan_portable_{}", uuid::Uuid::new_v4().simple());
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await
            .expect("schema");
        let url = format!("{base}?options=-c%20search_path%3D{schema}");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .expect("pg");
        dbs.push(Db::Postgres(pool, url, schema));
    }

    #[cfg(feature = "mysql")]
    if let Ok(base) = std::env::var("KERVAN_TEST_MYSQL_URL") {
        let admin = sqlx::MySqlPool::connect(&base).await.expect("MySQL");
        let database = format!("kervan_portable_{}", uuid::Uuid::new_v4().simple());
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {database}")))
            .execute(&admin)
            .await
            .expect("create");
        let (server, query) = base.split_once('?').unwrap_or((&base, ""));
        let (server, _) = server.rsplit_once('/').expect("url has a database");
        let url = format!("{server}/{database}?{query}");
        let pool = sqlx::MySqlPool::connect(&url).await.expect("connect");
        dbs.push(Db::MySql(pool, url, database));
    } else {
        eprintln!("!!! KERVAN_TEST_MYSQL_URL is not set: MySQL portable DDL is SKIPPED");
    }
    dbs
}

fn column_name(ty: ColumnType) -> String {
    format!("c_{}", ty.label().split('(').next().unwrap_or_default())
}

/// What a pull reads on each backend: the table's type, except the three types the section says
/// have no exact twin there.
fn expected(db: &str, ty: ColumnType) -> ColumnType {
    match (db, ty) {
        ("mysql", ColumnType::Uuid) => ColumnType::Varchar(36),
        ("sqlite", ColumnType::Numeric) => ColumnType::Text,
        _ => ty,
    }
}

#[tokio::test]
async fn each_row_pulls_as_the_section_says() {
    let rows = rows();
    assert!(rows.len() >= 13, "the table lost rows");
    for db in databases().await {
        let i = db.index();
        let columns: Vec<String> = rows
            .iter()
            .map(|row| match row.primary_key {
                true => format!("id {}", row.ddl[i]),
                false => format!("{} {}", column_name(row.ty), row.ddl[i]),
            })
            .collect();
        db.ok(&format!("CREATE TABLE portable ({})", columns.join(", ")))
            .await;
        let found = introspect::read(db.url(), &[]).await.expect("read");
        assert_eq!(found.problems, Vec::<String>::new(), "[{}]", db.name());
        let table = &found.tables[0];
        for row in &rows {
            let name = if row.primary_key { "id".to_string() } else { column_name(row.ty) };
            let column = table
                .columns
                .iter()
                .find(|c| c.name == name)
                .expect("column");
            assert_eq!(column.ty, expected(db.name(), row.ty), "[{}] {name}: `{}`", db.name(), row.ddl[i]);
            assert_eq!(column.nullable, !row.primary_key, "[{}] {name}", db.name());
        }
        assert_eq!(table.primary_key, "id", "[{}]", db.name());
        db.finish().await;
    }
}

#[tokio::test]
async fn enums_keys_indexes_and_alters_behave_as_the_section_says() {
    for db in databases().await {
        let name = db.name();
        let pk = rows()
            .into_iter()
            .find(|r| r.primary_key)
            .expect("key row")
            .ddl[db.index()]
        .clone();

        // Enums: PostgreSQL and MySQL read as enums (only PostgreSQL names the type); SQLite's
        // CHECK is not read, so a pull from SQLite gives text.
        match name {
            "postgres" => {
                db.ok("CREATE TYPE mood AS ENUM ('happy', 'sad')").await;
                db.ok(&format!("CREATE TABLE feelings (id {pk}, mood mood)"))
                    .await;
            }
            "mysql" => {
                db.ok(&format!("CREATE TABLE feelings (id {pk}, mood ENUM('happy', 'sad'))"))
                    .await
            }
            _ => {
                db.ok(&format!("CREATE TABLE feelings (id {pk}, mood TEXT CHECK (mood IN ('happy', 'sad')))"))
                    .await
            }
        }
        let found = introspect::read(db.url(), &[]).await.expect("read");
        let mood = found.tables[0].columns[1].ty;
        match (name, mood) {
            ("sqlite", ty) => assert_eq!(ty, ColumnType::Text, "[{name}]"),
            (_, ColumnType::Enum(e)) => {
                assert_eq!(e.values, ["happy", "sad"], "[{name}]");
                assert_eq!(e.type_name, if name == "postgres" { "mood" } else { "" }, "[{name}]");
            }
            (_, other) => panic!("[{name}] {other:?}"),
        }

        // Foreign keys: the table-level form is enforced everywhere.
        db.ok(&format!("CREATE TABLE users (id {pk}, email VARCHAR(255) NOT NULL UNIQUE)"))
            .await;
        db.ok(&format!(
            "CREATE TABLE posts (id {pk}, user_id BIGINT NOT NULL, title TEXT NOT NULL, \
             published BOOLEAN NOT NULL DEFAULT FALSE, CHECK (title <> ''), \
             FOREIGN KEY (user_id) REFERENCES users (id))"
        ))
        .await;
        assert!(
            db.run("INSERT INTO posts (user_id, title) VALUES (42, 'orphan')")
                .await
                .is_err(),
            "[{name}] the foreign key is enforced"
        );
        db.ok("INSERT INTO users (email) VALUES ('a@b.c')").await;
        db.ok("INSERT INTO posts (user_id, title) VALUES (1, 'first')")
            .await;
        assert!(
            db.run("INSERT INTO posts (user_id, title) VALUES (1, '')")
                .await
                .is_err(),
            "[{name}] CHECK is enforced"
        );
        assert!(
            db.run("INSERT INTO users (email) VALUES ('a@b.c')")
                .await
                .is_err(),
            "[{name}] UNIQUE is enforced"
        );

        // The column form of REFERENCES: MySQL 8 parses it and creates no foreign key.
        db.ok(&format!("CREATE TABLE notes (id {pk}, user_id BIGINT REFERENCES users (id))"))
            .await;
        let keys = introspect::read_foreign_keys(db.url()).await.expect("keys");
        let inline = keys.iter().any(|k| k.table == "notes");
        let mysql_before_9 = name == "mysql" && !mysql_version(&db).await.starts_with('9');
        assert_eq!(inline, !mysql_before_9, "[{name}] inline REFERENCES");

        // Index names: unique per database on PostgreSQL and SQLite, per table on MySQL.
        db.ok("CREATE INDEX by_user ON posts (user_id)").await;
        db.ok("CREATE UNIQUE INDEX users_email_unique ON users (email)")
            .await;
        let twice = db.run("CREATE INDEX by_user ON notes (user_id)").await;
        assert_eq!(twice.is_ok(), name == "mysql", "[{name}] same index name on another table: {twice:?}");

        // A NOT NULL column without a default, on a table with rows.
        let refused = db
            .run("ALTER TABLE posts ADD COLUMN score INT NOT NULL")
            .await;
        assert_eq!(refused.is_ok(), name == "mysql", "[{name}] NOT NULL without DEFAULT: {refused:?}");
        if refused.is_ok() {
            // MySQL filled the existing row with 0.
            db.ok("ALTER TABLE posts DROP COLUMN score").await;
        }
        db.ok("ALTER TABLE posts ADD COLUMN score INT NOT NULL DEFAULT 0")
            .await;

        // The plain ALTER TABLEs the section lists.
        db.ok("ALTER TABLE posts ADD COLUMN subtitle TEXT").await;
        db.ok("ALTER TABLE posts RENAME COLUMN subtitle TO summary")
            .await;
        db.ok("ALTER TABLE posts DROP COLUMN summary").await;
        db.ok("ALTER TABLE notes RENAME TO memos").await;
        db.finish().await;
    }
}

async fn mysql_version(db: &Db) -> String {
    match db {
        #[cfg(feature = "mysql")]
        Db::MySql(pool, ..) => sqlx::query_scalar::<_, String>("SELECT VERSION()")
            .fetch_one(pool)
            .await
            .expect("version"),
        _ => String::new(),
    }
}
