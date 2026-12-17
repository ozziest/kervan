//! The database: SQLite, PostgreSQL or MySQL from DATABASE_URL, statements built with
//! sea-query, and rows as JSON values typed by the table's columns.

use chrono::{DateTime, Utc};
use sea_query::{
    Alias, Asterisk, Expr, Func, InsertStatement, MysqlQueryBuilder, OnConflict, PostgresQueryBuilder, Query,
    SelectStatement, SimpleExpr, SqliteQueryBuilder,
};
use sea_query_binder::SqlxBinder;
use serde_json::{Value, json};
use sqlx::mysql::{MySqlPool, MySqlRow};
use sqlx::postgres::{PgPool, PgRow};
use sqlx::sqlite::{SqlitePool, SqliteRow};
use sqlx::{MySql, Postgres, Row as _, Sqlite, Transaction};

use super::error::{ApiError, ApiResult};
use super::validation::Form;
use crate::schema::{ColumnType, Table};

#[derive(Clone)]
pub enum Db {
    Sqlite(SqlitePool),
    Postgres(PgPool),
    MySql(MySqlPool),
}

pub enum Tx {
    Sqlite(Transaction<'static, Sqlite>),
    Postgres(Transaction<'static, Postgres>),
    MySql(Transaction<'static, MySql>),
}

/// Where a statement runs: the pool, or an open transaction.
pub enum Conn<'a> {
    Db(&'a Db),
    Tx(&'a mut Tx),
}

pub enum Rows {
    Sqlite(Vec<SqliteRow>),
    Postgres(Vec<PgRow>),
    MySql(Vec<MySqlRow>),
}

impl Db {
    pub async fn connect(url: &str) -> Result<Db, sqlx::Error> {
        Ok(if url.starts_with("sqlite:") {
            Db::Sqlite(SqlitePool::connect(url).await?)
        } else if url.starts_with("postgres") {
            Db::Postgres(PgPool::connect(url).await?)
        } else {
            Db::MySql(MySqlPool::connect(url).await?)
        })
    }

    pub async fn begin(&self) -> ApiResult<Tx> {
        Ok(match self {
            Db::Sqlite(p) => Tx::Sqlite(p.begin().await?),
            Db::Postgres(p) => Tx::Postgres(p.begin().await?),
            Db::MySql(p) => Tx::MySql(p.begin().await?),
        })
    }

    pub fn conn(&self) -> Conn<'_> {
        Conn::Db(self)
    }
}

impl Tx {
    pub async fn commit(self) -> ApiResult<()> {
        match self {
            Tx::Sqlite(t) => t.commit().await?,
            Tx::Postgres(t) => t.commit().await?,
            Tx::MySql(t) => t.commit().await?,
        }
        Ok(())
    }

    pub fn conn(&mut self) -> Conn<'_> {
        Conn::Tx(self)
    }
}

/// Runs `$stmt` with `$method` on whichever backend and executor `$conn` is.
macro_rules! on_conn {
    ($conn:expr, $stmt:expr, |$out:ident| $sqlite:expr, $pg:expr, $mysql:expr, $method:ident) => {
        match $conn {
            Conn::Db(Db::Sqlite(p)) => {
                let (sql, values) = $stmt.build_sqlx(SqliteQueryBuilder);
                let $out = sqlx::query_with(&sql, values).$method(p).await?;
                $sqlite
            }
            Conn::Tx(Tx::Sqlite(t)) => {
                let (sql, values) = $stmt.build_sqlx(SqliteQueryBuilder);
                let $out = sqlx::query_with(&sql, values).$method(&mut **t).await?;
                $sqlite
            }
            Conn::Db(Db::Postgres(p)) => {
                let (sql, values) = $stmt.build_sqlx(PostgresQueryBuilder);
                let $out = sqlx::query_with(&sql, values).$method(p).await?;
                $pg
            }
            Conn::Tx(Tx::Postgres(t)) => {
                let (sql, values) = $stmt.build_sqlx(PostgresQueryBuilder);
                let $out = sqlx::query_with(&sql, values).$method(&mut **t).await?;
                $pg
            }
            Conn::Db(Db::MySql(p)) => {
                let (sql, values) = $stmt.build_sqlx(MysqlQueryBuilder);
                let $out = sqlx::query_with(&sql, values).$method(p).await?;
                $mysql
            }
            Conn::Tx(Tx::MySql(t)) => {
                let (sql, values) = $stmt.build_sqlx(MysqlQueryBuilder);
                let $out = sqlx::query_with(&sql, values).$method(&mut **t).await?;
                $mysql
            }
        }
    };
}

impl Conn<'_> {
    fn is_sqlite(&self) -> bool {
        matches!(self, Conn::Db(Db::Sqlite(_)) | Conn::Tx(Tx::Sqlite(_)))
    }

    fn is_mysql(&self) -> bool {
        matches!(self, Conn::Db(Db::MySql(_)) | Conn::Tx(Tx::MySql(_)))
    }

    pub async fn rows<S: SqlxBinder>(&mut self, stmt: &S) -> ApiResult<Rows> {
        Ok(on_conn!(self, stmt, |rows| Rows::Sqlite(rows), Rows::Postgres(rows), Rows::MySql(rows), fetch_all))
    }

    /// Rows affected, and for MySQL the id an INSERT created.
    pub async fn execute<S: SqlxBinder>(&mut self, stmt: &S) -> ApiResult<(u64, u64)> {
        Ok(on_conn!(
            self,
            stmt,
            |r| (r.rows_affected(), r.last_insert_rowid() as u64),
            (r.rows_affected(), 0),
            (r.rows_affected(), r.last_insert_id()),
            execute
        ))
    }

    pub async fn select(&mut self, table: &Table, stmt: &SelectStatement) -> ApiResult<Vec<Form>> {
        self.rows(stmt).await?.decode(table)
    }

    pub async fn first(&mut self, table: &Table, stmt: &SelectStatement) -> ApiResult<Option<Form>> {
        Ok(self
            .select(table, stmt.clone().limit(1))
            .await?
            .into_iter()
            .next())
    }

    pub async fn count(&mut self, stmt: &SelectStatement) -> ApiResult<i64> {
        let mut stmt = stmt.clone();
        stmt.clear_selects().expr(Func::count(Expr::col(Asterisk)));
        let n = match self.rows(&stmt).await? {
            Rows::Sqlite(rows) => rows[0].try_get::<i64, _>(0)?,
            Rows::Postgres(rows) => rows[0].try_get::<i64, _>(0)?,
            Rows::MySql(rows) => rows[0].try_get::<i64, _>(0)?,
        };
        Ok(n)
    }

    pub async fn find(&mut self, table: &Table, id: i64) -> ApiResult<Option<Form>> {
        self.first(
            table,
            Query::select()
                .column(Asterisk)
                .from(Alias::new(table.name))
                .and_where(pk(id)),
        )
        .await
    }

    pub async fn insert(&mut self, table: &Table, form: &Form) -> ApiResult<Form> {
        let mut stmt = Query::insert();
        stmt.into_table(Alias::new(table.name));
        self.values(&mut stmt, table, form)?;
        if self.is_mysql() {
            let (_, id) = self.execute(&stmt).await?;
            return self
                .find(table, id as i64)
                .await?
                .ok_or_else(|| ApiError::Internal("inserted row is gone".into()));
        }
        stmt.returning_all();
        Ok(self.rows(&stmt).await?.decode(table)?.remove(0))
    }

    pub async fn update(&mut self, table: &Table, id: i64, form: &Form) -> ApiResult<Form> {
        if !form.is_empty() {
            let values = self.bind(table, form)?;
            let stmt = Query::update()
                .table(Alias::new(table.name))
                .values(values)
                .and_where(pk(id))
                .to_owned();
            self.execute(&stmt).await?;
        }
        self.find(table, id)
            .await?
            .ok_or_else(|| ApiError::not_found(table.name))
    }

    pub async fn delete(&mut self, table: &Table, id: i64) -> ApiResult<()> {
        self.execute(
            &Query::delete()
                .from_table(Alias::new(table.name))
                .and_where(pk(id))
                .to_owned(),
        )
        .await?;
        Ok(())
    }

    /// INSERT .. ON CONFLICT (column) DO UPDATE, and whether the row was there before.
    pub async fn upsert(&mut self, table: &Table, form: &Form, conflict: &'static str) -> ApiResult<(Form, bool)> {
        let key = form.get(conflict).cloned().unwrap_or(Value::Null);
        let find = Query::select()
            .column(Asterisk)
            .from(Alias::new(table.name))
            .and_where(Expr::col(Alias::new(conflict)).eq(self.value(table, conflict, &key)?))
            .to_owned();
        let existed = self.first(table, &find).await?.is_some();
        let mut stmt = Query::insert();
        stmt.into_table(Alias::new(table.name));
        self.values(&mut stmt, table, form)?;
        let updated: Vec<Alias> = form.keys().map(Alias::new).collect();
        stmt.on_conflict(
            OnConflict::column(Alias::new(conflict))
                .update_columns(updated)
                .to_owned(),
        );
        self.execute(&stmt).await?;
        let row = self
            .first(table, &find)
            .await?
            .ok_or_else(|| ApiError::Internal("upserted row is gone".into()))?;
        Ok((row, existed))
    }

    fn values(&self, stmt: &mut InsertStatement, table: &Table, form: &Form) -> ApiResult<()> {
        let (columns, values): (Vec<_>, Vec<_>) = self.bind(table, form)?.into_iter().unzip();
        stmt.columns(columns)
            .values(values)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(())
    }

    fn bind(&self, table: &Table, form: &Form) -> ApiResult<Vec<(Alias, SimpleExpr)>> {
        form.iter()
            .map(|(key, value)| Ok((Alias::new(key), self.value(table, key, value)?)))
            .collect()
    }

    /// A JSON value as the database wants it for this column.
    pub fn value(&self, table: &Table, column: &str, value: &Value) -> ApiResult<SimpleExpr> {
        let ty = table
            .column(column)
            .ok_or_else(|| ApiError::Internal(format!("no column {column}")))?
            .ty;
        Ok(match (ty, value) {
            (_, Value::Null) => SimpleExpr::Keyword(sea_query::Keyword::Null),
            (ColumnType::Boolean, v) => v.as_bool().into(),
            (ColumnType::BigInt | ColumnType::Integer, v) => v.as_i64().into(),
            (ColumnType::Timestamp, Value::String(s)) if !self.is_sqlite() => DateTime::parse_from_rfc3339(s)
                .map_err(|e| ApiError::Internal(e.to_string()))?
                .with_timezone(&Utc)
                .into(),
            (_, v) => v.as_str().map(str::to_string).into(),
        })
    }
}

pub fn pk(id: i64) -> SimpleExpr {
    Expr::col(Alias::new("id")).eq(id)
}

pub fn timestamp(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

/// Rows as JSON objects: the table's columns in order, each typed.
macro_rules! decode_rows {
    ($rows:expr, $table:expr, |$row:ident, $name:ident| $timestamp:expr) => {
        $rows
            .iter()
            .map(|$row| {
                let mut out = Form::new();
                for column in $table.columns {
                    let $name = column.name;
                    let value = match column.ty {
                        ColumnType::BigInt => json!($row.try_get::<Option<i64>, _>($name)?),
                        ColumnType::Integer => json!($row.try_get::<Option<i32>, _>($name)?),
                        ColumnType::Varchar(_) | ColumnType::Text => json!($row.try_get::<Option<String>, _>($name)?),
                        ColumnType::Boolean => json!($row.try_get::<Option<bool>, _>($name)?),
                        ColumnType::Timestamp => json!($timestamp),
                    };
                    out.insert($name.to_string(), value);
                }
                Ok(out)
            })
            .collect()
    };
}

impl Rows {
    pub fn decode(&self, table: &Table) -> ApiResult<Vec<Form>> {
        match self {
            Rows::Sqlite(rows) => decode_rows!(rows, table, |row, name| row.try_get::<Option<String>, _>(name)?),
            Rows::Postgres(rows) => {
                decode_rows!(rows, table, |row, name| row
                    .try_get::<Option<DateTime<Utc>>, _>(name)?
                    .map(timestamp))
            }
            Rows::MySql(rows) => {
                decode_rows!(rows, table, |row, name| row
                    .try_get::<Option<DateTime<Utc>>, _>(name)?
                    .map(timestamp))
            }
        }
    }
}

/// `SELECT * FROM table`, to add conditions to.
pub fn select_all(table: &Table) -> SelectStatement {
    Query::select()
        .column((Alias::new(table.name), Asterisk))
        .from(Alias::new(table.name))
        .to_owned()
}

/// `table.column` for a condition.
pub fn col(table: &str, column: &str) -> Expr {
    Expr::col((Alias::new(table), Alias::new(column)))
}
