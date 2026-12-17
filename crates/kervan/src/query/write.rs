//! INSERT / UPDATE / DELETE statements built from a form. Internal: handlers use them.

use sea_query::{
    ConditionalStatement, DeleteStatement, Expr, ExprTrait, InsertStatement, OnConflict, Query, ReturningClause,
    UpdateStatement,
};

use crate::error::Halt;
use crate::etag::WriteGuard;
use crate::record::Record;
use crate::schema::{Column, Table};
use crate::value::{SqlValue, to_typed};

/// Converts every form field to its column type. Keys that are not columns of `table` stop the
/// statement: only schema identifiers may become SQL. At this point the client data was already
/// checked (400) by `form::check_types`, so a failure here comes from a hook: 500.
fn typed_fields(table: &Table, form: &Record) -> Result<Vec<(Column, SqlValue)>, Halt> {
    form.as_map()
        .iter()
        .map(|(key, value)| {
            let column = table.find(key).ok_or_else(|| {
                Halt::internal(format!("form contains \"{key}\", which is not a column of {}", table.name))
            })?;
            let typed = to_typed(column, value).map_err(|e| {
                Halt::internal(format!("form value for {} set by code is invalid: {}", column.qualified(), e.message()))
            })?;
            Ok((column, typed))
        })
        .collect()
}

/// `RETURNING <all columns>`. Added by `db/write.rs` on SQLite and PostgreSQL; MySQL has no
/// RETURNING and reads the row back in the same transaction instead.
pub(crate) fn returning_all(table: &'static Table) -> ReturningClause {
    Query::returning().columns(table.columns.iter().map(|c| c.name))
}

/// `INSERT INTO t (..) VALUES (..)`
pub(crate) fn insert(table: &'static Table, form: &Record) -> Result<InsertStatement, Halt> {
    let fields = typed_fields(table, form)?;
    let mut stmt = Query::insert();
    stmt.into_table(table.name);
    if fields.is_empty() {
        stmt.or_default_values();
    } else {
        stmt.columns(fields.iter().map(|(c, _)| c.name));
        stmt.values(fields.into_iter().map(|(_, v)| Expr::val(v)))
            .map_err(|e| Halt::internal(format!("cannot build INSERT: {e}")))?;
    }
    Ok(stmt)
}

/// `INSERT INTO t (..) VALUES (..) ON CONFLICT (conflict..) DO UPDATE SET c = excluded.c ..`
/// (SQLite and PostgreSQL; MySQL upserts in `db/mysql_write.rs`). The update sets every form column except the conflict columns and
/// `keep` (the created timestamp). With nothing else to set it re-sets the conflict columns to
/// themselves, so the existing row still comes back.
pub(crate) fn upsert(
    table: &'static Table,
    form: &Record,
    conflict: &[Column],
    keep: &[Column],
) -> Result<InsertStatement, Halt> {
    let mut stmt = insert(table, form)?;
    let mut set: Vec<&'static str> = form
        .as_map()
        .keys()
        .filter_map(|key| table.find(key))
        .filter(|c| !conflict.contains(c) && !keep.contains(c))
        .map(|c| c.name)
        .collect();
    if set.is_empty() {
        set = conflict.iter().map(|c| c.name).collect();
    }
    let mut on_conflict = OnConflict::columns(conflict.iter().map(|c| c.name));
    on_conflict.update_columns(set);
    stmt.on_conflict(on_conflict);
    Ok(stmt)
}

/// `UPDATE t SET .. WHERE pk = id`, plus the guard of `Resource::version`:
/// `SET version = version + 1` (integer version) and `AND version = <If-Match value>`.
/// `None` when there is nothing to set.
pub(crate) fn update(
    table: &'static Table,
    id: &SqlValue,
    form: &Record,
    guard: &WriteGuard,
) -> Result<Option<UpdateStatement>, Halt> {
    let mut fields = typed_fields(table, form)?;
    if fields.is_empty() {
        return Ok(None);
    }
    let bumped = guard.bumped();
    // Kervan owns a counted version: a value a hook put in the form does not replace the + 1.
    if let Some(column) = bumped {
        fields.retain(|(c, _)| *c != column);
    }
    let pk = table.primary_key;
    let mut stmt = Query::update();
    stmt.table(table.name)
        .values(fields.into_iter().map(|(c, v)| (c.name, Expr::val(v))))
        .and_where(Expr::col((pk.table, pk.name)).eq(id.clone()));
    if let Some(column) = bumped {
        stmt.value(column.name, Expr::col((column.table, column.name)).add(1));
    }
    guarded(&mut stmt, guard);
    Ok(Some(stmt))
}

/// `AND version = <If-Match value>` when the write is conditional.
fn guarded(stmt: &mut impl ConditionalStatement, guard: &WriteGuard) {
    if let Some((column, value)) = guard.condition() {
        stmt.and_where(Expr::col((column.table, column.name)).eq(value.clone()));
    }
}

/// `UPDATE t SET column = now WHERE pk = id AND column IS NULL`.
/// No row changed means another request deleted it first.
pub(crate) fn soft_delete(
    table: &'static Table,
    id: &SqlValue,
    column: Column,
    now: &str,
    guard: &WriteGuard,
) -> Result<UpdateStatement, Halt> {
    let typed = to_typed(column, &serde_json::Value::from(now)).map_err(|e| {
        Halt::internal(format!("soft delete time for {} is invalid: {}", column.qualified(), e.message()))
    })?;
    let pk = table.primary_key;
    let mut stmt = Query::update();
    stmt.table(table.name)
        .value(column.name, Expr::val(typed))
        .and_where(Expr::col((pk.table, pk.name)).eq(id.clone()))
        .and_where(Expr::col((column.table, column.name)).is_null());
    guarded(&mut stmt, guard);
    Ok(stmt)
}

/// `DELETE FROM t WHERE pk = id [AND version = <If-Match value>]`
pub(crate) fn delete(table: &'static Table, id: &SqlValue, guard: &WriteGuard) -> DeleteStatement {
    let pk = table.primary_key;
    let mut stmt = Query::delete();
    stmt.from_table(table.name)
        .and_where(Expr::col((pk.table, pk.name)).eq(id.clone()));
    guarded(&mut stmt, guard);
    stmt
}

/// `SELECT <all columns> FROM t WHERE pk = id`
pub(crate) fn by_pk(table: &'static Table, id: &SqlValue) -> sea_query::SelectStatement {
    let pk = table.primary_key;
    let mut stmt = Query::select();
    stmt.columns(table.columns.iter().map(|c| (c.table, c.name)))
        .from(table.name)
        .and_where(Expr::col((pk.table, pk.name)).eq(id.clone()));
    stmt
}
