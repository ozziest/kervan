//! Update / patch: the related rows already stored for the parent, and their removal
//! (`.replace()`, `.sync()`).

use std::sync::Arc;

use sea_query::{Expr, ExprTrait, Query};
use serde_json::Value;

use super::write::Run;
use crate::context::NestedRows;
use crate::endpoints::Nested;
use crate::error::Halt;
use crate::handlers::link::typed_one;
use crate::policy::Action;
use crate::query::SelectQuery;
use crate::record::Record;
use crate::schema::{Pivot, Table};

/// The table whose rows a relation's update replaces: the related table for has_many, the pivot
/// table (with `.pivot(..)`) for through. `None`: a through without `.pivot(..)`.
pub(crate) fn rows_table<S>(nested: &Nested<S>) -> Option<&'static Table> {
    match nested.relation.pivot {
        Some(_) => nested.pivot_table,
        None => Some(nested.view.table),
    }
}

/// The rows stored for this parent: has_many rows (not soft-deleted) or pivot rows, with the
/// relation's fixed columns.
pub(crate) async fn stored<S>(run: &Run<'_, S>, nested: &Nested<S>, parent_key: &Value) -> Result<Vec<Record>, Halt> {
    let relation = nested.relation;
    let Some(table) = rows_table(nested) else { return Ok(Vec::new()) };
    let mut query = SelectQuery::new(table);
    match relation.pivot {
        Some(pivot) => {
            query.where_eq(pivot.local, parent_key.clone())?;
            for eq in relation.pivot_fixed() {
                query.where_eq(eq.column, eq.json())?;
            }
        }
        None => {
            query.where_eq(relation.remote, parent_key.clone())?;
            for eq in relation.remote_fixed() {
                query.where_eq(eq.column, eq.json())?;
            }
            if let Some(column) = nested.soft_delete {
                query.where_null(column)?;
            }
        }
    }
    run.db.all(&query).await
}

/// Removes `rows` (stored rows of this parent): `before_remove` first (it may keep a row by
/// taking it out of the list, or refuse), then the related table's delete policy on each
/// has_many row, then DELETE (or a soft delete when the related table has one). Returns the
/// removed rows.
pub(crate) async fn remove<S: Send + Sync + 'static>(
    run: &Run<'_, S>,
    nested: &Nested<S>,
    parent: &Record,
    rows: Vec<Record>,
) -> Result<Vec<Record>, Halt> {
    let Some(table) = rows_table(nested) else {
        return Err(Halt::internal("a through relation without .pivot(..) has no rows to remove one by one"));
    };
    let mut rows = rows;
    if !nested.before_remove.is_empty() {
        let ctx = NestedRows {
            req: run.req.clone(),
            db: run.db.clone(),
            state: Arc::clone(run.state),
            endpoint: run.endpoint,
            action: run.action,
            name: nested.name(),
            parent: parent.clone(),
            rows,
        };
        rows = nested.before_remove.run(ctx).await?.rows;
    }
    let soft = match nested.relation.pivot {
        None => nested.soft_delete,
        Some(_) => None,
    };
    let now = Value::from(crate::value::format_timestamp(&crate::value::now()));
    for (n, row) in rows.iter().enumerate() {
        if nested.relation.pivot.is_none() {
            run.policies
                .authorize_row(table.name, run.req, run.db, Action::Delete, Some(row), &Record::new(), n == 0)
                .await?;
        }
        let key = row
            .get(table.primary_key)
            .cloned()
            .ok_or_else(|| Halt::internal(format!("nested {}: a stored row has no key", nested.name())))?;
        match soft {
            Some(column) => {
                run.db
                    .update(table, key, &Record::new().with(column, now.clone()))
                    .await?;
            }
            None => {
                run.db.delete(table, key).await?;
            }
        }
    }
    Ok(rows)
}

/// A through relation without `.pivot(..)`: every link of this parent goes, in one DELETE.
pub(crate) async fn unlink_all<S>(
    run: &Run<'_, S>,
    nested: &Nested<S>,
    pivot: Pivot,
    parent_key: &Value,
) -> Result<(), Halt> {
    let mut stmt = Query::delete();
    stmt.from_table(pivot.table())
        .and_where(Expr::col((pivot.table(), pivot.local.name)).eq(typed_one(pivot.local, parent_key)?));
    for eq in nested.relation.pivot_fixed() {
        stmt.and_where(Expr::col((pivot.table(), eq.column.name)).eq(eq.sql()));
    }
    run.db.execute(&stmt).await?;
    Ok(())
}
