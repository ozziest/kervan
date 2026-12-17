use crate::policy::Action;
use std::sync::Arc;

use sea_query::{Expr, Query};
use serde_json::Value;

use super::*;
use crate::context::{EndpointInfo, NestedRow, NestedRows};
use crate::db::Db;
use crate::endpoints::Nested;
use crate::endpoints::nested::Change;
use crate::error::Halt;
use crate::handlers::link::{same, typed_one};
use crate::handlers::shared::step;
use crate::http::Request;
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::{Column, Pivot, RelationKind, Table};

/// The relation's fixed columns (`.where_eq(..)`) on a new related row.
fn fix<S>(nested: &Nested<S>, row: &mut Record) {
    for eq in nested.relation.remote_fixed() {
        row.set(eq.column, eq.json());
    }
}

fn stamp<S>(nested: &Nested<S>, row: &mut Record, is_new: bool) {
    if let Some((created, updated)) = nested.timestamps {
        if is_new {
            crate::form::stamp(row, &[created, updated]);
        } else {
            crate::form::stamp(row, &[updated]);
        }
    }
}

/// What the write steps need to build hook contexts.
pub(crate) struct Run<'r, S> {
    pub req: &'r Request,
    pub db: &'r Db,
    pub state: &'r Arc<S>,
    pub endpoint: EndpointInfo,
    /// `Create` on insert, `Update` on update and patch.
    pub action: Action,
    /// Every table's policy: related rows run their own table's rules.
    pub policies: &'r crate::policy::Policies,
}

/// An update or patch with `.sync()` on a has_many: rows that carry their key update that row.
pub(crate) fn syncing<S>(nested: &Nested<S>, action: Action) -> bool {
    action == Action::Update && nested.change == Some(Change::Sync) && nested.kind == RelationKind::HasMany
}

/// An update or patch with `.replace()`: the stored rows go first.
fn replacing<S>(nested: &Nested<S>, action: Action) -> bool {
    action == Action::Update && nested.change == Some(Change::Replace)
}

/// The values Kervan sets on every row it writes, in this order: the relation's fixed columns,
/// `.timestamps(..)`, `.key(..)`, `.position(..)`. (The parent link is set by the caller.) A
/// row that `.sync()` updates keeps its key and its created timestamp.
fn fill<S>(nested: &Nested<S>, index: usize, key_column: Option<Column>, row: &mut Record) {
    let is_new = key_column.is_none_or(|column| !row.contains(column));
    fix(nested, row);
    stamp(nested, row, is_new);
    if let (Some(key), Some(column), true) = (nested.key, key_column, is_new) {
        row.set(column, key.generate());
    }
    if let Some(column) = nested.position {
        row.set(column, index as i64);
    }
}

/// `before_each` on every row, then `before_write` on all of them, then INSERT each, then
/// `after_write`. Returns the rows as stored.
///
/// A row whose key is one of `existing` (`.sync()`) is an UPDATE of that row instead, after the
/// related table's update policy.
async fn write_rows<S: Send + Sync + 'static>(
    run: &Run<'_, S>,
    nested: &Nested<S>,
    table: &'static Table,
    parent: &Record,
    rows: Vec<Record>,
    existing: &[Record],
) -> Result<Vec<Record>, Halt> {
    let mut ready = Vec::with_capacity(rows.len());
    for (index, row) in rows.into_iter().enumerate() {
        if nested.before_each.is_empty() {
            ready.push(row);
            continue;
        }
        let ctx = NestedRow {
            req: run.req.clone(),
            db: run.db.clone(),
            state: Arc::clone(run.state),
            endpoint: run.endpoint,
            action: run.action,
            name: nested.name(),
            index,
            parent: parent.clone(),
            row,
        };
        ready.push(nested.before_each.run_recording(ctx, index == 0).await?.row);
    }
    let mut rows = ready;
    if !nested.before_write.is_empty() {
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
        rows = nested.before_write.run(ctx).await?.rows;
    }
    let pk = table.primary_key;
    let mut stored = Vec::with_capacity(rows.len());
    let mut updates = 0;
    for row in &rows {
        let old = row.get(pk).and_then(|key| {
            existing
                .iter()
                .find(|r| r.get(pk).is_some_and(|k| same(k, key)))
        });
        match old {
            Some(old) => {
                let key = old.get(pk).cloned().unwrap_or(Value::Null);
                let mut changes = row.clone();
                changes.remove(pk);
                run.policies
                    .authorize_row(table.name, run.req, run.db, Action::Update, Some(old), &changes, updates == 0)
                    .await?;
                updates += 1;
                let row = run.db.update(table, key, &changes).await?.ok_or_else(|| {
                    Halt::internal(format!("nested {}: a stored row disappeared during the update", nested.name()))
                })?;
                stored.push(row);
            }
            None => stored.push(run.db.insert_row(table, row).await?),
        }
    }
    if !nested.after_write.is_empty() {
        let ctx = NestedRows {
            req: run.req.clone(),
            db: run.db.clone(),
            state: Arc::clone(run.state),
            endpoint: run.endpoint,
            action: run.action,
            name: nested.name(),
            parent: parent.clone(),
            rows: stored,
        };
        stored = nested.after_write.run(ctx).await?.rows;
    }
    Ok(stored)
}

/// Step 5a, before the parent INSERT: has_one rows are created (or found) and their key goes
/// into the parent's foreign key.
pub(crate) async fn write_before<S: Send + Sync + 'static>(
    run: &Run<'_, S>,
    entries: &[Entry<'_, S>],
    form: &mut Record,
    written: &mut Vec<(&'static str, Vec<Record>)>,
) -> Result<(), Halt> {
    for entry in entries
        .iter()
        .filter(|e| e.nested.kind == RelationKind::HasOne)
    {
        let nested = entry.nested;
        step(&format!("nested.{}", nested.name()));
        let row = match &entry.payload {
            // `before_insert` emptied it: nothing to write, the foreign key stays as the form has it.
            Payload::Create(rows) if rows.is_empty() => continue,
            Payload::Create(rows) => {
                let table = nested.view.table;
                let mut row = rows[0].clone();
                fill(nested, 0, Some(table.primary_key), &mut row);
                write_rows(run, nested, table, form, vec![row], &[])
                    .await?
                    .into_iter()
                    .next()
                    .ok_or_else(|| Halt::internal(format!("nested {}: before_write removed the row", nested.name())))?
            }
            Payload::Link(_) => entry
                .linked
                .first()
                .cloned()
                .ok_or_else(|| Halt::internal("nested link without its row passed the check"))?,
        };
        let key = row.get(nested.relation.remote).cloned().ok_or_else(|| {
            Halt::internal(format!("nested {}: the row has no {}", nested.name(), nested.relation.remote.qualified()))
        })?;
        form.set(nested.relation.local, key);
        written.push((nested.name(), vec![row]));
    }
    Ok(())
}

/// Step 5b, after the parent row is written: has_many rows with the parent's key, through pivot
/// rows. On update / patch, `.replace()` removes the stored rows first and `.sync()` updates,
/// adds and removes; the removed rows go into `removed`.
pub(crate) async fn write_after<S: Send + Sync + 'static>(
    run: &Run<'_, S>,
    entries: &[Entry<'_, S>],
    item: &Record,
    written: &mut Vec<(&'static str, Vec<Record>)>,
    removed: &mut Vec<(&'static str, Vec<Record>)>,
) -> Result<(), Halt> {
    for entry in entries
        .iter()
        .filter(|e| e.nested.kind != RelationKind::HasOne)
    {
        let nested = entry.nested;
        let relation = nested.relation;
        step(&format!("nested.{}", nested.name()));
        let parent_key = item.get(relation.local).cloned().ok_or_else(|| {
            Halt::internal(format!("nested {}: the row has no {}", nested.name(), relation.local.qualified()))
        })?;
        match (&entry.payload, relation.pivot) {
            (Payload::Create(rows), _) => {
                let table = nested.view.table;
                let mut existing = Vec::new();
                if syncing(nested, run.action) {
                    existing = super::remove::stored(run, nested, &parent_key).await?;
                    check_owned(nested, rows, &existing)?;
                    let pk = table.primary_key;
                    let gone: Vec<Record> = existing
                        .iter()
                        .filter(|old| {
                            !rows.iter().any(|r| match (r.get(pk), old.get(pk)) {
                                (Some(a), Some(b)) => same(a, b),
                                _ => false,
                            })
                        })
                        .cloned()
                        .collect();
                    removed.push((nested.name(), super::remove::remove(run, nested, item, gone).await?));
                } else if replacing(nested, run.action) {
                    let old = super::remove::stored(run, nested, &parent_key).await?;
                    removed.push((nested.name(), super::remove::remove(run, nested, item, old).await?));
                }
                let rows = rows
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        let mut row = row.clone();
                        row.set(relation.remote, parent_key.clone());
                        fill(nested, index, Some(table.primary_key), &mut row);
                        row
                    })
                    .collect();
                let stored = write_rows(run, nested, table, item, rows, &existing).await?;
                written.push((nested.name(), stored));
            }
            (Payload::Link(ids), Some(pivot)) => {
                if replacing(nested, run.action) {
                    if nested.pivot_table.is_some() {
                        let old = super::remove::stored(run, nested, &parent_key).await?;
                        removed.push((nested.name(), super::remove::remove(run, nested, item, old).await?));
                    } else {
                        super::remove::unlink_all(run, nested, pivot, &parent_key).await?;
                    }
                }
                if let Some(table) = nested.pivot_table {
                    // `.pivot(&TABLE)`: one record per link, through the row steps.
                    let rows = ids
                        .iter()
                        .enumerate()
                        .map(|(index, id)| {
                            let mut row = Record::new()
                                .with(pivot.local, parent_key.clone())
                                .with(pivot.remote, id.clone());
                            for eq in relation.pivot_fixed() {
                                row.set(eq.column, eq.json());
                            }
                            let now = Value::from(crate::value::format_timestamp(&crate::value::now()));
                            for column in &nested.pivot_timestamps {
                                row.set(*column, now.clone());
                            }
                            if let Some(key) = nested.key {
                                row.set(table.primary_key, key.generate());
                            }
                            if let Some(column) = nested.position {
                                row.set(column, index as i64);
                            }
                            row
                        })
                        .collect();
                    write_rows(run, nested, table, item, rows, &[]).await?;
                } else if !ids.is_empty() {
                    link_all(run.db, nested, pivot, &parent_key, ids).await?;
                }
                written.push((nested.name(), entry.linked.clone()));
            }
            (Payload::Link(_), None) => {
                return Err(Halt::internal("a has_many nested link passed the build checks"));
            }
        }
    }
    Ok(())
}

/// `.sync()`: a row that names a key must be one of this parent's stored rows; otherwise a
/// `reference` error on its key, for every such row at once.
fn check_owned<S>(nested: &Nested<S>, rows: &[Record], existing: &[Record]) -> Result<(), Halt> {
    let pk = nested.view.table.primary_key;
    let mut errors = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(key) = row.get(pk) else { continue };
        if !existing
            .iter()
            .any(|old| old.get(pk).is_some_and(|k| same(k, key)))
        {
            let path = format!("{}.{i}.{}", nested.key_in_body(), pk.name);
            errors.push((path.clone(), vec![Message::new("reference").with("field", path)]));
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(crate::error::ApiError::validation(errors).into()) }
}

/// A through link without `.pivot(..)`: one multi-row INSERT of the two link columns, the
/// fixed columns and `.pivot_timestamps(..)`.
async fn link_all<S>(db: &Db, nested: &Nested<S>, pivot: Pivot, parent_key: &Value, ids: &[Value]) -> Result<(), Halt> {
    let relation = nested.relation;
    let local = typed_one(pivot.local, parent_key)?;
    let now = Value::from(crate::value::format_timestamp(&crate::value::now()));
    let stamps = nested
        .pivot_timestamps
        .iter()
        .map(|c| typed_one(*c, &now))
        .collect::<Result<Vec<_>, _>>()?;
    // `.pivot_where_eq(..)`: every pivot row gets the fixed values.
    let fixed: Vec<_> = relation.pivot_fixed().collect();
    let mut columns = vec![pivot.local.name, pivot.remote.name];
    columns.extend(nested.pivot_timestamps.iter().map(|c| c.name));
    columns.extend(fixed.iter().map(|eq| eq.column.name));
    let mut stmt = Query::insert();
    stmt.into_table(pivot.table()).columns(columns);
    for id in ids {
        let mut row = vec![Expr::val(local.clone()), Expr::val(typed_one(pivot.remote, id)?)];
        row.extend(stamps.iter().map(|v| Expr::val(v.clone())));
        row.extend(fixed.iter().map(|eq| Expr::val(eq.sql())));
        stmt.values(row)
            .map_err(|e| Halt::internal(format!("cannot build INSERT: {e}")))?;
    }
    db.execute(&stmt).await?;
    Ok(())
}
