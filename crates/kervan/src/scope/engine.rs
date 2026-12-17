//! A resolved `Scope` as a search engine filter. The engine's documents hold only the index's
//! `keys`, and an engine cannot run SQL: a `where_in_select` is first read from the database
//! (one query per `where_in_select`, on search endpoints only) and sent as the list it returned.

use std::future::Future;
use std::pin::Pin;

use sea_query::{Expr, ExprTrait, Query};
use serde_json::Value;

use super::{Arg, Kind, Node, Scope};
use crate::db::Db;
use crate::db::Shape;
use crate::error::Halt;
use crate::query::{Connector, Op};
use crate::schema::{Column, Table};
use crate::search::{SearchFilter, engine_ops, engine_value};
use crate::value::to_typed;

impl Scope {
    /// The scope for a search engine. `Ok(None)` for `all()`. A column the index does not hold,
    /// or cannot match with that operator, is a 500 that names it: the engine's `total` and
    /// pages would be wrong without it.
    pub(crate) async fn engine_filter(
        &self,
        index: &str,
        keys: &[Column],
        db: &Db,
    ) -> Result<Option<SearchFilter>, Halt> {
        match &self.kind {
            Kind::All => Ok(None),
            Kind::Nothing => Ok(Some(SearchFilter::Any(Vec::new()))),
            Kind::Node(node) => engine_node(node, index, keys, db).await.map(Some),
        }
    }
}

fn engine_node<'a>(
    node: &'a Node,
    index: &'a str,
    keys: &'a [Column],
    db: &'a Db,
) -> Pin<Box<dyn Future<Output = Result<SearchFilter, Halt>> + Send + 'a>> {
    Box::pin(async move {
        match node {
            Node::Group(connector, items) => {
                let mut out = Vec::new();
                for item in items {
                    out.push(engine_node(item, index, keys, db).await?);
                }
                Ok(if *connector == Connector::And { SearchFilter::All(out) } else { SearchFilter::Any(out) })
            }
            Node::Cond(column, op, arg) => {
                usable(index, keys, *column, *op)?;
                let values = match arg {
                    Arg::None => Vec::new(),
                    Arg::One(v) => vec![value(*column, v)?],
                    Arg::Two(a, b) => vec![value(*column, a)?, value(*column, b)?],
                    Arg::Many(vs) => vs
                        .iter()
                        .map(|v| value(*column, v))
                        .collect::<Result<_, _>>()?,
                };
                Ok(SearchFilter::Cond { column: *column, op: *op, values })
            }
            Node::Select { column, negated, .. } => {
                let op = if *negated { Op::NotIn } else { Op::In };
                usable(index, keys, *column, op)?;
                let values = select_values(node, db).await?;
                let values: Vec<Value> = values
                    .iter()
                    .map(|v| value(*column, v))
                    .collect::<Result<_, _>>()?;
                // `IN ()` is no row, `NOT IN ()` every row; an engine may refuse an empty list.
                Ok(match (values.is_empty(), negated) {
                    (true, false) => SearchFilter::Any(Vec::new()),
                    (true, true) => SearchFilter::All(Vec::new()),
                    _ => SearchFilter::Cond { column: *column, op, values },
                })
            }
        }
    })
}

/// The values the inner query of a `where_in_select` returns, read from the database with the
/// same SQL the narrowed queries use.
async fn select_values(node: &Node, db: &Db) -> Result<Vec<Value>, Halt> {
    let Node::Select { select, negated, filter, .. } = node else { return Ok(Vec::new()) };
    let mut stmt = Query::select();
    stmt.column((select.table, select.name))
        .from(select.table)
        .distinct();
    if *negated {
        stmt.and_where(Expr::col((select.table, select.name)).is_not_null());
    }
    if let Some(condition) = super::apply::inner_condition(filter, select.table, db.backend())? {
        stmt.cond_where(condition);
    }
    // The one column is decoded by its schema type; no other column of that table is needed.
    let table = Table { name: select.table, primary_key: *select, columns: &[] };
    let extra = [(select.name.to_string(), *select)];
    let rows = db
        .fetch_rows(&stmt, Shape { table: &table, extra: &extra })
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| r.get(*select).cloned())
        .filter(|v| !v.is_null())
        .collect())
}

fn usable(index: &str, keys: &[Column], column: Column, op: Op) -> Result<(), Halt> {
    if keys.contains(&column) && engine_ops(column).contains(&op) {
        return Ok(());
    }
    Err(Halt::internal(format!(
        "scope: search index `{index}` cannot match `{}` with {}; add it to the index's keys \
         (a column the engine compares exactly: a number, boolean, text, enum, UUID, date or time; \
         LIKE never reaches an engine)",
        column.qualified(),
        op.label()
    )))
}

fn value(column: Column, value: &Value) -> Result<Value, Halt> {
    let typed = to_typed(column, value).map_err(|e| {
        Halt::internal(format!("scope: value {value} does not fit {}: {}", column.qualified(), e.message()))
    })?;
    engine_value(&typed)
}
