//! Writes on MySQL, which has no `RETURNING`: write, then read the row by its primary key on the
//! same connection, inside one transaction. Without a request transaction Kervan opens a short
//! one, so nobody can change the row between the write and the read.
//!
//! Upsert: `SELECT .. FOR UPDATE` on the conflict columns, then `UPDATE` the row found or `INSERT`.
//! Two requests can both find nothing and both insert; the second gets a duplicate key (1062).
//! It is retried once from a savepoint, and then finds the first one's row. A deadlock (1213)
//! ends the whole transaction in MySQL: it is retried once only in the short transaction Kervan
//! owns; inside a request transaction it is a 409, because earlier writes of the request are gone.
//!
//! Every statement is built by sea-query with bound values (`?`); the savepoint SQL is fixed text.

use sea_query::{Expr, ExprTrait, LockType, Query, QueryStatementWriter};
use sqlx::mysql::{MySqlConnection, MySqlDatabaseError, MySqlQueryResult};

use super::decode::mysql_row;
use super::exec::mysql_query;
use super::tx::Tx;
use super::{Database, Db};
use crate::error::{ApiError, Halt};
use crate::etag::WriteGuard;
use crate::query::write;
use crate::record::Record;
use crate::schema::{Column, Table};
use crate::value::{SqlValue, to_typed};

/// MySQL error numbers.
const DUPLICATE_KEY: u16 = 1062;
const DEADLOCK: u16 = 1213;

/// The fixed answer when concurrent writes could not be sorted out. No SQL, no values.
const BUSY: &str = "Another request changed this item at the same time. Try again.";

enum Fail {
    Db(sqlx::Error),
    Halt(Halt),
}

impl From<Halt> for Fail {
    fn from(h: Halt) -> Self {
        Fail::Halt(h)
    }
}

impl From<sqlx::Error> for Fail {
    fn from(e: sqlx::Error) -> Self {
        Fail::Db(e)
    }
}

impl Fail {
    fn code(&self) -> Option<u16> {
        match self {
            Fail::Db(e) => e
                .as_database_error()?
                .try_downcast_ref::<MySqlDatabaseError>()
                .map(|e| e.number()),
            Fail::Halt(_) => None,
        }
    }

    fn into_halt(self) -> Halt {
        match self.code() {
            Some(DEADLOCK) => busy(),
            _ => match self {
                Fail::Db(e) => e.into(),
                Fail::Halt(h) => h,
            },
        }
    }
}

enum Op<'a> {
    Insert(&'a Record),
    Update(&'a SqlValue, &'a Record, &'a WriteGuard),
    SoftDelete(&'a SqlValue, Column, &'a str, &'a WriteGuard),
    Upsert(&'a Record, &'a [Column], &'a [Column]),
}

impl Db {
    pub(crate) async fn mysql_insert(&self, table: &'static Table, form: &Record) -> Result<Record, Halt> {
        let (row, _) = self.mysql_run(table, Op::Insert(form)).await?;
        row.ok_or_else(|| Halt::internal("INSERT: the new row is not found by its primary key"))
    }

    pub(crate) async fn mysql_update(
        &self,
        table: &'static Table,
        id: &SqlValue,
        form: &Record,
        guard: &WriteGuard,
    ) -> Result<Option<Record>, Halt> {
        Ok(self.mysql_run(table, Op::Update(id, form, guard)).await?.0)
    }

    pub(crate) async fn mysql_soft_delete(
        &self,
        table: &'static Table,
        id: &SqlValue,
        column: Column,
        now: &str,
        guard: &WriteGuard,
    ) -> Result<Option<Record>, Halt> {
        Ok(self
            .mysql_run(table, Op::SoftDelete(id, column, now, guard))
            .await?
            .0)
    }

    pub(crate) async fn mysql_upsert(
        &self,
        table: &'static Table,
        form: &Record,
        conflict: &[Column],
        keep: &[Column],
    ) -> Result<(Record, bool), Halt> {
        let (row, existed) = self
            .mysql_run(table, Op::Upsert(form, conflict, keep))
            .await?;
        let row = row.ok_or_else(|| Halt::internal("upsert: the row is not found by its primary key"))?;
        Ok((row, existed))
    }

    /// Runs `op` in the request transaction, or in a short one of its own.
    async fn mysql_run(&self, table: &'static Table, op: Op<'_>) -> Result<(Option<Record>, bool), Halt> {
        if let Some(handle) = &self.tx {
            let mut guard = handle.0.lock().await;
            let Some(Tx::MySql(tx)) = guard.as_mut() else {
                return Err(Halt::internal("the request transaction has finished, or is not a MySQL one"));
            };
            return apply(tx, self, table, &op).await.map_err(Fail::into_halt);
        }
        let Database::MySql(pool) = &self.pool else {
            return Err(Halt::internal("a MySQL write on a pool that is not MySQL"));
        };
        let mut retried = false;
        loop {
            let mut tx = pool.begin().await?;
            match apply(&mut tx, self, table, &op).await {
                Ok(done) => {
                    tx.commit().await?;
                    return Ok(done);
                }
                Err(fail) => {
                    // Dropping `tx` would roll back too; saying it keeps the connection clean now.
                    let _ = tx.rollback().await;
                    if fail.code() == Some(DEADLOCK) && !retried {
                        retried = true;
                        continue;
                    }
                    return Err(fail.into_halt());
                }
            }
        }
    }
}

async fn apply(
    conn: &mut MySqlConnection,
    db: &Db,
    table: &'static Table,
    op: &Op<'_>,
) -> Result<(Option<Record>, bool), Fail> {
    match *op {
        Op::Insert(form) => Ok((Some(insert(conn, db, table, form).await?), false)),
        Op::Update(id, form, guard) => {
            if let Some(stmt) = write::update(table, id, form, guard)? {
                // The connection counts matched rows (sqlx sets CLIENT_FOUND_ROWS), so 0 means
                // the row no longer has the version the guard expects.
                let done = run(conn, db, &stmt).await?;
                if guard.condition().is_some() && done.rows_affected() == 0 {
                    return Ok((None, true));
                }
            }
            // The form may change the primary key itself: read the row by its new key.
            let id = match form.get(table.primary_key) {
                Some(value) if !value.is_null() => typed(table.primary_key, value)?,
                _ => id.clone(),
            };
            Ok((by_pk(conn, db, table, &id).await?, true))
        }
        Op::SoftDelete(id, column, now, guard) => {
            // `column IS NULL` is in the WHERE, so a changed row really was soft-deleted now.
            let done = run(conn, db, &write::soft_delete(table, id, column, now, guard)?).await?;
            if done.rows_affected() == 0 {
                return Ok((None, true));
            }
            Ok((by_pk(conn, db, table, id).await?, true))
        }
        Op::Upsert(form, conflict, keep) => upsert(conn, db, table, form, conflict, keep).await,
    }
}

async fn upsert(
    conn: &mut MySqlConnection,
    db: &Db,
    table: &'static Table,
    form: &Record,
    conflict: &[Column],
    keep: &[Column],
) -> Result<(Option<Record>, bool), Fail> {
    sqlx::raw_sql("SAVEPOINT kervan_upsert")
        .execute(&mut *conn)
        .await?;
    let mut retried = false;
    loop {
        match upsert_once(conn, db, table, form, conflict, keep).await {
            Ok(done) => {
                sqlx::raw_sql("RELEASE SAVEPOINT kervan_upsert")
                    .execute(&mut *conn)
                    .await?;
                return Ok(done);
            }
            Err(fail) if fail.code() == Some(DUPLICATE_KEY) && !retried => {
                retried = true;
                sqlx::raw_sql("ROLLBACK TO SAVEPOINT kervan_upsert")
                    .execute(&mut *conn)
                    .await?;
            }
            // The retry found no row and still hit the key: a delete and an insert raced it.
            Err(fail) if fail.code() == Some(DUPLICATE_KEY) => return Err(Fail::Halt(busy())),
            Err(fail) => return Err(fail),
        }
    }
}

fn busy() -> Halt {
    ApiError::new(axum::http::StatusCode::CONFLICT, "conflict.busy", BUSY).into()
}

async fn upsert_once(
    conn: &mut MySqlConnection,
    db: &Db,
    table: &'static Table,
    form: &Record,
    conflict: &[Column],
    keep: &[Column],
) -> Result<(Option<Record>, bool), Fail> {
    let mut find = Query::select();
    find.columns(table.columns.iter().map(|c| (c.table, c.name)))
        .from(table.name);
    for column in conflict {
        let value = form.get(*column).cloned().unwrap_or_default();
        find.and_where(Expr::col((column.table, column.name)).eq(typed(*column, &value)?));
    }
    find.limit(1).lock(LockType::Update);
    let Some(existing) = fetch(conn, db, table, &find).await?.into_iter().next() else {
        return Ok((Some(insert(conn, db, table, form).await?), false));
    };
    let pk = table.primary_key;
    let id = typed(pk, existing.get(pk).unwrap_or(&serde_json::Value::Null))?;
    let mut set = Record::new();
    for (name, value) in form.as_map() {
        if let Some(column) = table.find(name)
            && !conflict.contains(&column)
            && !keep.contains(&column)
        {
            set.set(column, value.clone());
        }
    }
    if let Some(stmt) = write::update(table, &id, &set, &WriteGuard::default())? {
        run(conn, db, &stmt).await?;
    }
    Ok((by_pk(conn, db, table, &id).await?, true))
}

/// `INSERT`, then the row by the key the form gave, or by `LAST_INSERT_ID()`.
async fn insert(conn: &mut MySqlConnection, db: &Db, table: &'static Table, form: &Record) -> Result<Record, Fail> {
    let done = run(conn, db, &write::insert(table, form)?).await?;
    let pk = table.primary_key;
    let id = match form.get(pk) {
        Some(value) if !value.is_null() => typed(pk, value)?,
        _ if done.last_insert_id() != 0 => typed(pk, &serde_json::Value::from(done.last_insert_id()))?,
        _ => {
            return Err(Halt::internal(format!(
                "INSERT into {} on MySQL: the primary key {} was not in the form and is not AUTO_INCREMENT, \
                 so the new row cannot be found. fix: make it AUTO_INCREMENT, or set it in a before hook.",
                table.name,
                pk.qualified()
            ))
            .into());
        }
    };
    let row = by_pk(conn, db, table, &id).await?;
    Ok(row.ok_or_else(|| Halt::internal("INSERT: the new row is not found by its primary key"))?)
}

async fn by_pk(
    conn: &mut MySqlConnection,
    db: &Db,
    table: &'static Table,
    id: &SqlValue,
) -> Result<Option<Record>, Fail> {
    Ok(fetch(conn, db, table, &write::by_pk(table, id))
        .await?
        .into_iter()
        .next())
}

async fn run<S: QueryStatementWriter>(conn: &mut MySqlConnection, db: &Db, stmt: &S) -> Result<MySqlQueryResult, Fail> {
    let (sql, values) = db.render(stmt);
    tracing::trace!(target: "kervan::sql", %sql);
    crate::inspector::watch(&sql, async { Ok(mysql_query(&sql, values)?.execute(conn).await?) }).await
}

async fn fetch<S: QueryStatementWriter>(
    conn: &mut MySqlConnection,
    db: &Db,
    table: &Table,
    stmt: &S,
) -> Result<Vec<Record>, Fail> {
    let (sql, values) = db.render(stmt);
    tracing::trace!(target: "kervan::sql", %sql);
    let rows = crate::inspector::watch(&sql, async {
        mysql_query(&sql, values)?
            .fetch_all(conn)
            .await
            .map_err(Fail::from)
    })
    .await?;
    Ok(rows
        .iter()
        .map(|r| mysql_row(r, table.into()))
        .collect::<Result<_, _>>()?)
}

fn typed(column: Column, value: &serde_json::Value) -> Result<SqlValue, Halt> {
    to_typed(column, value)
        .map_err(|e| Halt::internal(format!("value for {} is invalid: {}", column.qualified(), e.message())))
}
