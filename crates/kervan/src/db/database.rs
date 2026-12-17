use std::str::FromStr;

use sqlx::postgres::PgPool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool};

use super::pool;

/// Which SQL dialect a pool speaks.
///
/// `#[non_exhaustive]`: a feature (`mysql`) adds a variant, so a `match` needs a `_` arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backend {
    Sqlite,
    Postgres,
    /// MySQL 8.0+ or MariaDB 10.6+ (feature `mysql`).
    #[cfg(feature = "mysql")]
    MySql,
}

/// The connection pool. Cheap to clone.
///
/// `#[non_exhaustive]`: a feature (`mysql`) adds a variant, so a `match` needs a `_` arm.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Database {
    Sqlite(SqlitePool),
    Postgres(PgPool),
    #[cfg(feature = "mysql")]
    MySql(sqlx::MySqlPool),
}

impl Database {
    /// Connects using the URL scheme: `sqlite:` / `sqlite://` or `postgres://` / `postgresql://`.
    ///
    /// SQLite databases are created if missing and use WAL mode with foreign keys enabled.
    /// Idle connections are pinged only after [`PING_AFTER_IDLE`](crate::db::PING_AFTER_IDLE).
    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        if url.starts_with("sqlite:") {
            let options = SqliteConnectOptions::from_str(url)?
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal)
                .foreign_keys(true);
            Ok(Database::Sqlite(pool::options().connect_with(options).await?))
        } else if url.starts_with("postgres://") || url.starts_with("postgresql://") {
            Ok(Database::Postgres(pool::options().connect(url).await?))
        } else if url.starts_with("mysql://") || url.starts_with("mariadb://") {
            mysql_pool(url).await
        } else {
            Err(sqlx::Error::Configuration(
                "DATABASE_URL must start with `sqlite:`, `postgres://`, `postgresql://` or `mysql://`".into(),
            ))
        }
    }

    /// `SELECT 1` on one connection of the pool (readiness checks).
    pub(crate) async fn ping(&self) -> Result<(), sqlx::Error> {
        match self {
            Database::Sqlite(pool) => sqlx::query("SELECT 1").execute(pool).await.map(|_| ()),
            Database::Postgres(pool) => sqlx::query("SELECT 1").execute(pool).await.map(|_| ()),
            #[cfg(feature = "mysql")]
            Database::MySql(pool) => sqlx::query("SELECT 1").execute(pool).await.map(|_| ()),
        }
    }

    /// Open and idle connections of the pool (metrics).
    pub(crate) fn pool_stats(&self) -> (u32, usize) {
        match self {
            Database::Sqlite(pool) => (pool.size(), pool.num_idle()),
            Database::Postgres(pool) => (pool.size(), pool.num_idle()),
            #[cfg(feature = "mysql")]
            Database::MySql(pool) => (pool.size(), pool.num_idle()),
        }
    }

    /// Closes the pool: waits for the connections in use to come back, then closes them all.
    /// Later queries fail. `BuiltApp::serve` calls it when it stops.
    pub async fn close(&self) {
        match self {
            Database::Sqlite(pool) => pool.close().await,
            Database::Postgres(pool) => pool.close().await,
            #[cfg(feature = "mysql")]
            Database::MySql(pool) => pool.close().await,
        }
    }

    /// A pool that connects only when a query actually runs. For unit tests of hooks.
    /// Call it inside a Tokio runtime (`#[tokio::test]`).
    pub fn lazy_for_tests() -> Self {
        match SqlitePool::connect_lazy("sqlite::memory:") {
            Ok(pool) => Database::Sqlite(pool),
            // `sqlite::memory:` is a constant, valid URL; parsing it cannot fail in practice.
            Err(_) => Database::Sqlite(SqlitePool::connect_lazy_with(SqliteConnectOptions::new().in_memory(true))),
        }
    }

    pub fn backend(&self) -> Backend {
        match self {
            Database::Sqlite(_) => Backend::Sqlite,
            Database::Postgres(_) => Backend::Postgres,
            #[cfg(feature = "mysql")]
            Database::MySql(_) => Backend::MySql,
        }
    }
}

impl From<SqlitePool> for Database {
    fn from(pool: SqlitePool) -> Self {
        Database::Sqlite(pool)
    }
}

impl From<PgPool> for Database {
    fn from(pool: PgPool) -> Self {
        Database::Postgres(pool)
    }
}

#[cfg(feature = "mysql")]
async fn mysql_pool(url: &str) -> Result<Database, sqlx::Error> {
    // MariaDB speaks the MySQL protocol; sqlx only knows the `mysql://` scheme.
    let url = url.replacen("mariadb://", "mysql://", 1);
    Ok(Database::MySql(super::mysql::connect(&url).await?))
}

#[cfg(not(feature = "mysql"))]
async fn mysql_pool(_url: &str) -> Result<Database, sqlx::Error> {
    Err(sqlx::Error::Configuration(
        "a mysql:// URL needs the `mysql` feature: kervan = { version = \"..\", features = [\"mysql\"] }".into(),
    ))
}

#[cfg(feature = "mysql")]
impl From<sqlx::MySqlPool> for Database {
    fn from(pool: sqlx::MySqlPool) -> Self {
        Database::MySql(pool)
    }
}
