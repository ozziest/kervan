use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use super::{Include, IncludeQuery, WithRequest};
use crate::db::Db;
use crate::error::Halt;
use crate::http::Request;
use crate::query::{Order, SelectQuery};
use crate::record::Record;
use crate::schema::{Column, RelationKind};
use crate::value::to_typed;

/// Values per `IN (..)` query; well under the bind limits of SQLite and PostgreSQL.
const CHUNK: usize = 500;

/// A through query also selects the pivot column that holds the parent's key, under this name.
const LINK: &str = "kervan_link";

/// The alias of a selected pivot column: `kervan_pivot_<name>`.
fn pivot_alias(column: Column) -> String {
    format!("kervan_pivot_{}", column.name)
}

type LoadFuture<'a> = Pin<Box<dyn Future<Output = Result<(), Halt>> + Send + 'a>>;

/// Adds every requested relation to `rows` (raw rows; the parent's view runs later).
pub(crate) fn load<'a>(
    db: &'a Db,
    req: &'a Request,
    includes: &'a [Include],
    requested: &'a [WithRequest],
    rows: &'a mut [Record],
) -> LoadFuture<'a> {
    Box::pin(async move {
        for request in requested {
            let Some(include) = includes.iter().find(|i| i.name() == request.name) else {
                // A hook removed or renamed an include of `ctx.conditions.with`: nothing to load.
                return Err(Halt::internal(format!("with: `{}` is not an include of this endpoint", request.name)));
            };
            load_one(db, req, include, request, rows).await?;
        }
        Ok(())
    })
}

async fn load_one(
    db: &Db,
    req: &Request,
    include: &Include,
    request: &WithRequest,
    rows: &mut [Record],
) -> Result<(), Halt> {
    let relation = include.relation;
    let mut keys: Vec<Value> = Vec::new();
    for row in rows.iter() {
        if let Some(value) = row.get(relation.local).filter(|v| !v.is_null())
            && !keys.contains(value)
        {
            keys.push(value.clone());
        }
    }

    let mut related: Vec<Record> = Vec::new();
    let mut base =
        if keys.is_empty() { SelectQuery::new(include.view.table) } else { narrowed(db, req, include).await? };
    if !keys.is_empty()
        && let Some(scope) = crate::scope::resolve(&include.row_scopes, include.view.table.name, req, db).await?
    {
        if scope.is_none() {
            keys.clear();
        }
        scope.narrow(&mut base, db.backend())?;
    }
    // The column the parents' keys are matched against, and which says whose row it is: the
    // related table's for has_one / has_many, the pivot's for through.
    let link = relation.pivot.map_or(relation.remote, |p| p.local);
    if !keys.is_empty() && relation.pivot.is_some() {
        base.through(relation)?;
        base.select_pivot(link, LINK.to_string())?;
        for column in &include.pivot {
            base.select_pivot(*column, pivot_alias(*column))?;
        }
    }
    // has_one / has_many: the relation's fixed conditions (`audiences.target_type =
    // 'activities'`). A through relation's are added by `through` above.
    if !keys.is_empty() && relation.pivot.is_none() {
        for eq in relation.remote_fixed() {
            base.where_eq(eq.column, eq.json())?;
        }
    }
    for chunk in keys.chunks(CHUNK) {
        let typed = chunk
            .iter()
            .map(|v| to_typed(link, v))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| {
                Halt::internal(format!(
                    "include {}: key does not fit {}: {}",
                    relation.name,
                    link.qualified(),
                    e.message()
                ))
            })?;
        let mut query = base.clone();
        query.where_in(link, typed)?;
        for (column, value) in &include.scope {
            query.where_eq(*column, value.clone())?;
        }
        if let Some(column) = include.soft_delete {
            query.where_null(column)?;
        }
        for (column, order) in &include.order {
            query.order_by(*column, *order)?;
        }
        let pk = include.view.table.primary_key;
        if !query.is_ordered_by(pk) {
            query.order_by(pk, Order::Asc)?;
        }
        if let Some(n) = include.limit {
            query.limit_per(link, n)?;
        }
        related.extend(db.all(&query).await?);
    }

    // Children first, on the raw related rows (their link columns are still there).
    load(db, req, &include.children, &request.children, &mut related).await?;

    let mut grouped: HashMap<String, Vec<Value>> = HashMap::new();
    for mut row in related {
        let key = if relation.pivot.is_some() { row.take_extra(LINK) } else { row.get(link).cloned() }
            .map(|v| v.to_string())
            .unwrap_or_default();
        let mut pivot = serde_json::Map::new();
        for column in &include.pivot {
            pivot.insert(column.name.to_string(), row.take_extra(&pivot_alias(*column)).unwrap_or(Value::Null));
        }
        let mut shown = include
            .presenter
            .apply(row, req, request.fields.as_deref())?;
        if !include.pivot.is_empty() {
            shown.set_extra("pivot", Value::Object(pivot));
        }
        grouped.entry(key).or_default().push(shown.into_json());
    }
    for row in rows.iter_mut() {
        let key = row
            .get(relation.local)
            .filter(|v| !v.is_null())
            .map(Value::to_string);
        let found = key.and_then(|k| grouped.get(&k));
        let value = match relation.kind {
            RelationKind::HasOne => found
                .and_then(|list| list.first().cloned())
                .unwrap_or(Value::Null),
            RelationKind::HasMany | RelationKind::Through => Value::Array(found.cloned().unwrap_or_default()),
        };
        row.set_extra(relation.name, value);
    }
    Ok(())
}

/// The include's `before_query` hooks on an empty query of the related table, once per request.
/// Kervan's own conditions come after, so the hooks can only narrow the rows.
async fn narrowed(db: &Db, req: &Request, include: &Include) -> Result<SelectQuery, Halt> {
    let query = SelectQuery::new(include.view.table);
    if include.before_query.is_empty() {
        return Ok(query);
    }
    let ctx = IncludeQuery { req: req.clone(), db: db.clone(), include: include.name(), query };
    let ctx = include.before_query.run(ctx).await?;
    if ctx.query.table().name != include.view.table.name {
        return Err(Halt::internal(format!(
            "include {}: before_query replaced the query with one on {}",
            include.name(),
            ctx.query.table().name
        )));
    }
    if ctx.query.shapes_rows() {
        return Err(Halt::internal(format!(
            "include {}: before_query set an order, limit or offset; use Include::order_by / Include::limit",
            include.name()
        )));
    }
    Ok(ctx.query)
}
