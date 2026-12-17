//! The only place that hands SQL text to sqlx. See the safety invariant in `db/mod.rs`.

use sea_query::{QueryStatementWriter, Values};
use sqlx::{AssertSqlSafe, Row};

use super::bind::{RawParam, bind_pg, bind_raw_pg, bind_raw_sqlite, bind_sqlite};
#[cfg(feature = "mysql")]
use super::bind::{bind_mysql, bind_raw_mysql};
use super::decode::{Shape, pg_raw_row, pg_row, sqlite_raw_row, sqlite_row};
#[cfg(feature = "mysql")]
use super::decode::{mysql_raw_row, mysql_row};
use super::tx::Tx;
use super::{Database, Db};
use crate::error::Halt;
use crate::record::Record;

impl Db {
    /// Runs a statement and decodes every row with `table`'s generated column types.
    pub(crate) async fn fetch_rows<S: QueryStatementWriter>(
        &self,
        stmt: &S,
        shape: impl Into<Shape<'_>>,
    ) -> Result<Vec<Record>, Halt> {
        let shape = shape.into();
        let (sql, values) = self.render(stmt);
        tracing::trace!(target: "kervan::sql", %sql);
        crate::inspector::watch(&sql, async {
            match &self.tx {
                None => match &self.pool {
                    Database::Sqlite(pool) => {
                        let rows = sqlite_query(&sql, values)?.fetch_all(pool).await?;
                        rows.iter().map(|r| sqlite_row(r, shape)).collect()
                    }
                    Database::Postgres(pool) => {
                        let rows = pg_query(&sql, values)?.fetch_all(pool).await?;
                        rows.iter().map(|r| pg_row(r, shape)).collect()
                    }
                    #[cfg(feature = "mysql")]
                    Database::MySql(pool) => {
                        let rows = mysql_query(&sql, values)?.fetch_all(pool).await?;
                        rows.iter().map(|r| mysql_row(r, shape)).collect()
                    }
                },
                Some(handle) => {
                    let mut guard = handle.0.lock().await;
                    match guard.as_mut().ok_or_else(finished)? {
                        Tx::Sqlite(tx) => {
                            let rows = sqlite_query(&sql, values)?.fetch_all(&mut **tx).await?;
                            rows.iter().map(|r| sqlite_row(r, shape)).collect()
                        }
                        Tx::Postgres(tx) => {
                            let rows = pg_query(&sql, values)?.fetch_all(&mut **tx).await?;
                            rows.iter().map(|r| pg_row(r, shape)).collect()
                        }
                        #[cfg(feature = "mysql")]
                        Tx::MySql(tx) => {
                            let rows = mysql_query(&sql, values)?.fetch_all(&mut **tx).await?;
                            rows.iter().map(|r| mysql_row(r, shape)).collect()
                        }
                    }
                }
            }
        })
        .await
    }

    /// Runs a `SELECT COUNT(*)` statement.
    pub(crate) async fn fetch_count<S: QueryStatementWriter>(&self, stmt: &S) -> Result<i64, Halt> {
        let (sql, values) = self.render(stmt);
        tracing::trace!(target: "kervan::sql", %sql);
        let count = crate::inspector::watch(&sql, async {
            Ok::<_, Halt>(match &self.tx {
                None => match &self.pool {
                    Database::Sqlite(pool) => sqlite_query(&sql, values)?
                        .fetch_one(pool)
                        .await?
                        .try_get::<i64, _>(0)?,
                    Database::Postgres(pool) => pg_query(&sql, values)?
                        .fetch_one(pool)
                        .await?
                        .try_get::<i64, _>(0)?,
                    #[cfg(feature = "mysql")]
                    Database::MySql(pool) => mysql_query(&sql, values)?
                        .fetch_one(pool)
                        .await?
                        .try_get::<i64, _>(0)?,
                },
                Some(handle) => {
                    let mut guard = handle.0.lock().await;
                    match guard.as_mut().ok_or_else(finished)? {
                        Tx::Sqlite(tx) => sqlite_query(&sql, values)?
                            .fetch_one(&mut **tx)
                            .await?
                            .try_get::<i64, _>(0)?,
                        Tx::Postgres(tx) => pg_query(&sql, values)?
                            .fetch_one(&mut **tx)
                            .await?
                            .try_get::<i64, _>(0)?,
                        #[cfg(feature = "mysql")]
                        Tx::MySql(tx) => mysql_query(&sql, values)?
                            .fetch_one(&mut **tx)
                            .await?
                            .try_get::<i64, _>(0)?,
                    }
                }
            })
        })
        .await?;
        Ok(count)
    }

    /// Runs a statement without rows. Returns the number of affected rows.
    pub(crate) async fn execute<S: QueryStatementWriter>(&self, stmt: &S) -> Result<u64, Halt> {
        let (sql, values) = self.render(stmt);
        tracing::trace!(target: "kervan::sql", %sql);
        let affected = crate::inspector::watch(&sql, async {
            Ok::<_, Halt>(match &self.tx {
                None => match &self.pool {
                    Database::Sqlite(pool) => sqlite_query(&sql, values)?
                        .execute(pool)
                        .await?
                        .rows_affected(),
                    Database::Postgres(pool) => pg_query(&sql, values)?.execute(pool).await?.rows_affected(),
                    #[cfg(feature = "mysql")]
                    Database::MySql(pool) => mysql_query(&sql, values)?
                        .execute(pool)
                        .await?
                        .rows_affected(),
                },
                Some(handle) => {
                    let mut guard = handle.0.lock().await;
                    match guard.as_mut().ok_or_else(finished)? {
                        Tx::Sqlite(tx) => sqlite_query(&sql, values)?
                            .execute(&mut **tx)
                            .await?
                            .rows_affected(),
                        Tx::Postgres(tx) => pg_query(&sql, values)?
                            .execute(&mut **tx)
                            .await?
                            .rows_affected(),
                        #[cfg(feature = "mysql")]
                        Tx::MySql(tx) => mysql_query(&sql, values)?
                            .execute(&mut **tx)
                            .await?
                            .rows_affected(),
                    }
                }
            })
        })
        .await?;
        Ok(affected)
    }
}

impl Db {
    /// Runs raw SQL written in code (`&'static str`), with every value bound as a parameter, and
    /// decodes rows by the types the database reports.
    pub(crate) async fn raw_rows(&self, sql: &'static str, params: Vec<RawParam>) -> Result<Vec<Record>, Halt> {
        tracing::trace!(target: "kervan::sql", sql, "raw");
        let sql = AssertSqlSafe(sql);
        crate::inspector::watch(sql.0, async {
            match &self.tx {
                None => match &self.pool {
                    Database::Sqlite(pool) => bind_raw_sqlite(sqlx::query(sql), params)
                        .fetch_all(pool)
                        .await?
                        .iter()
                        .map(sqlite_raw_row)
                        .collect(),
                    Database::Postgres(pool) => bind_raw_pg(sqlx::query(sql), params)
                        .fetch_all(pool)
                        .await?
                        .iter()
                        .map(pg_raw_row)
                        .collect(),
                    #[cfg(feature = "mysql")]
                    Database::MySql(pool) => mysql_raw(sql.0, params)?
                        .fetch_all(pool)
                        .await?
                        .iter()
                        .map(mysql_raw_row)
                        .collect(),
                },
                Some(handle) => {
                    let mut guard = handle.0.lock().await;
                    match guard.as_mut().ok_or_else(finished)? {
                        Tx::Sqlite(tx) => bind_raw_sqlite(sqlx::query(sql), params)
                            .fetch_all(&mut **tx)
                            .await?
                            .iter()
                            .map(sqlite_raw_row)
                            .collect(),
                        Tx::Postgres(tx) => bind_raw_pg(sqlx::query(sql), params)
                            .fetch_all(&mut **tx)
                            .await?
                            .iter()
                            .map(pg_raw_row)
                            .collect(),
                        #[cfg(feature = "mysql")]
                        Tx::MySql(tx) => mysql_raw(sql.0, params)?
                            .fetch_all(&mut **tx)
                            .await?
                            .iter()
                            .map(mysql_raw_row)
                            .collect(),
                    }
                }
            }
        })
        .await
    }

    /// `raw_rows` for a statement without rows: the number of affected rows.
    pub(crate) async fn raw_affected(&self, sql: &'static str, params: Vec<RawParam>) -> Result<u64, Halt> {
        tracing::trace!(target: "kervan::sql", sql, "raw");
        let sql = AssertSqlSafe(sql);
        let affected = crate::inspector::watch(sql.0, async {
            Ok::<_, Halt>(match &self.tx {
                None => match &self.pool {
                    Database::Sqlite(pool) => bind_raw_sqlite(sqlx::query(sql), params)
                        .execute(pool)
                        .await?
                        .rows_affected(),
                    Database::Postgres(pool) => bind_raw_pg(sqlx::query(sql), params)
                        .execute(pool)
                        .await?
                        .rows_affected(),
                    #[cfg(feature = "mysql")]
                    Database::MySql(pool) => mysql_raw(sql.0, params)?
                        .execute(pool)
                        .await?
                        .rows_affected(),
                },
                Some(handle) => {
                    let mut guard = handle.0.lock().await;
                    match guard.as_mut().ok_or_else(finished)? {
                        Tx::Sqlite(tx) => bind_raw_sqlite(sqlx::query(sql), params)
                            .execute(&mut **tx)
                            .await?
                            .rows_affected(),
                        Tx::Postgres(tx) => bind_raw_pg(sqlx::query(sql), params)
                            .execute(&mut **tx)
                            .await?
                            .rows_affected(),
                        #[cfg(feature = "mysql")]
                        Tx::MySql(tx) => mysql_raw(sql.0, params)?
                            .execute(&mut **tx)
                            .await?
                            .rows_affected(),
                    }
                }
            })
        })
        .await?;
        Ok(affected)
    }
}

type SqliteQuery = sqlx::query::Query<'static, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>;
type PgQuery = sqlx::query::Query<'static, sqlx::Postgres, sqlx::postgres::PgArguments>;

// `sql` comes from `Db::render` (sea-query + schema identifiers), never from client input.
fn sqlite_query(sql: &str, values: Values) -> Result<SqliteQuery, Halt> {
    bind_sqlite(sqlx::query(AssertSqlSafe(sql.to_string())), values)
}

fn pg_query(sql: &str, values: Values) -> Result<PgQuery, Halt> {
    bind_pg(sqlx::query(AssertSqlSafe(sql.to_string())), values)
}

#[cfg(feature = "mysql")]
pub(crate) type MySqlQuery = sqlx::query::Query<'static, sqlx::MySql, sqlx::mysql::MySqlArguments>;

#[cfg(feature = "mysql")]
pub(crate) fn mysql_query(sql: &str, values: Values) -> Result<MySqlQuery, Halt> {
    bind_mysql(sqlx::query(AssertSqlSafe(sql.to_string())), values)
}

/// Raw SQL on MySQL: `$N` → `?` (`raw_mysql.rs`), params in the order the `?`s appear. The text
/// comes only from the developer's `&'static str`; values are bound, never written into it.
#[cfg(feature = "mysql")]
fn mysql_raw(sql: &'static str, params: Vec<RawParam>) -> Result<MySqlQuery, Halt> {
    let translated = super::raw_mysql::translated(sql).map_err(|e| Halt::internal(format!("{e}. SQL: {sql}")))?;
    let ordered = translated
        .order
        .iter()
        .map(|&k| {
            params
                .get(k)
                .cloned()
                .ok_or_else(|| Halt::internal(format!("raw SQL uses ${} but got {} param(s)", k + 1, params.len())))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(bind_raw_mysql(sqlx::query(AssertSqlSafe(translated.sql)), ordered))
}

fn finished() -> Halt {
    Halt::internal(
        "the request transaction is already finished. A `Db` from a transactional request was used \
         after the response (for example, moved into tokio::spawn). Use an event \
         (`*_event` / `after_commit_event`), which gets a pool handle.",
    )
}
