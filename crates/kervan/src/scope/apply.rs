//! A resolved `Scope` as SQL: for the queries it narrows and for parent checks.

use sea_query::{Cond, Condition, Expr, ExprTrait, Query};
use serde_json::Value;

use super::{Arg, Kind, Node, Scope};
use crate::db::Backend;
use crate::error::Halt;
use crate::query::{Connector, FilterCond, FilterField, FilterValue, Op, SelectQuery, like_text};
use crate::schema::{Column, ColumnType, Table};
use crate::value::{SqlValue, to_typed};

impl Scope {
    /// `AND (<scope>)` on `query`. `all()` adds nothing.
    pub(crate) fn narrow(&self, query: &mut SelectQuery, backend: Backend) -> Result<(), Halt> {
        if let Some((condition, text)) = self.condition(query.table(), backend)? {
            query.and_group(condition, text);
        }
        Ok(())
    }

    /// The scope as one SQL condition on `table`, with its text; `None` for `all()`.
    pub(crate) fn condition(
        &self,
        table: &'static Table,
        backend: Backend,
    ) -> Result<Option<(Condition, String)>, Halt> {
        match &self.kind {
            Kind::All => Ok(None),
            // No row matches; a constant the database cannot read any other way.
            Kind::Nothing => Ok(Some((Cond::all().add(Expr::cust("1 = 0")), "scope: no row".to_string()))),
            Kind::Node(node) => {
                let (condition, text) = sql(node, Owner::Table(table), backend, true)?;
                Ok(Some((condition, format!("scope: {text}"))))
            }
        }
    }
}

/// The table a node's columns must be on: the scope's table (checked column by column), or the
/// table of a `where_in_select` (a `Column` names only its table, so checked by that name).
#[derive(Clone, Copy)]
enum Owner {
    Table(&'static Table),
    Name(&'static str),
}

impl Owner {
    fn check(self, column: Column) -> Result<(), Halt> {
        let (ok, name) = match self {
            Owner::Table(table) => (table.contains(&column), table.name),
            Owner::Name(name) => (column.table == name, name),
        };
        if ok {
            Ok(())
        } else {
            Err(Halt::internal(format!("scope of {name}: column `{}` is not on that table", column.qualified())))
        }
    }
}

/// One node as SQL and as text. `top`: the outermost group is written without parentheses.
fn sql(node: &Node, owner: Owner, backend: Backend, top: bool) -> Result<(Condition, String), Halt> {
    match node {
        Node::Cond(column, op, arg) => {
            owner.check(*column)?;
            let cond = filter_cond(*column, *op, arg, backend)?;
            let text = match arg {
                Arg::None => format!("{} {}", column.qualified(), op.label()),
                _ => format!("{} {} {}", column.qualified(), op.label(), cond.shown),
            };
            Ok((Cond::all().add(cond.expr(backend)), text))
        }
        Node::Select { column, negated, select, filter } => {
            owner.check(*column)?;
            compatible(*column, *select)?;
            let mut sub = Query::select();
            sub.column((select.table, select.name)).from(select.table);
            let mut where_text = Vec::new();
            if *negated {
                sub.and_where(Expr::col((select.table, select.name)).is_not_null());
                where_text.push(format!("{} is not null", select.qualified()));
            }
            // `where_in_select` turns a `none()` filter into none() / all(), so only these remain.
            if let Kind::Node(inner) = &filter.kind {
                // After `is not null … AND`, an OR group keeps its parentheses in the text.
                let (condition, text) = sql(inner, Owner::Name(select.table), backend, !*negated)?;
                sub.cond_where(condition);
                where_text.push(text);
            }
            let col = Expr::col((column.table, column.name));
            let expr = if *negated { col.not_in_subquery(sub) } else { col.in_subquery(sub) };
            let mut text = format!(
                "{} {} (SELECT {} FROM {}",
                column.qualified(),
                op_word(*negated),
                select.qualified(),
                select.table
            );
            if !where_text.is_empty() {
                text.push_str(&format!(" WHERE {}", where_text.join(" AND ")));
            }
            text.push(')');
            Ok((Cond::all().add(expr), text))
        }
        Node::Group(connector, items) => {
            let mut group = if *connector == Connector::And { Cond::all() } else { Cond::any() };
            let mut texts = Vec::new();
            for item in items {
                let (condition, text) = sql(item, owner, backend, false)?;
                group = group.add(condition);
                texts.push(text);
            }
            let joined = texts.join(if *connector == Connector::And { " AND " } else { " OR " });
            Ok((group, if top { joined } else { format!("({joined})") }))
        }
    }
}

/// A `where_in_select` filter as SQL on the table it reads, for the engine's `select_values`.
pub(super) fn inner_condition(
    filter: &Scope,
    table: &'static str,
    backend: Backend,
) -> Result<Option<Condition>, Halt> {
    match &filter.kind {
        Kind::Node(node) => sql(node, Owner::Name(table), backend, true).map(|(c, _)| Some(c)),
        _ => Ok(None),
    }
}

fn op_word(negated: bool) -> &'static str {
    if negated { "NOT IN" } else { "IN" }
}

/// The condition in the form `?q=` filters use, so both are written to SQL by the same code.
fn filter_cond(column: Column, op: Op, arg: &Arg, backend: Backend) -> Result<FilterCond, Halt> {
    if op.is_case_insensitive() && backend == Backend::Sqlite {
        return Err(Halt::internal(format!(
            "scope: {} on `{}` needs PostgreSQL or MySQL; SQLite has no case-insensitive LIKE",
            op.label(),
            column.qualified()
        )));
    }
    if op.is_ordering() && column.ty == ColumnType::Numeric && backend == Backend::Sqlite {
        return Err(Halt::internal(format!(
            "scope: `{}` is NUMERIC, which SQLite compares as text; {} would let the wrong rows through",
            column.qualified(),
            op.label()
        )));
    }
    let (value, shown) = match arg {
        Arg::None => (FilterValue::None, String::new()),
        Arg::One(Value::String(text)) if op.is_like() => {
            if !matches!(column.ty, ColumnType::Text | ColumnType::Varchar(_)) {
                return Err(Halt::internal(format!(
                    "scope: {} needs a text column, `{}` is not",
                    op.label(),
                    column.qualified()
                )));
            }
            (FilterValue::One(SqlValue::from(like_text(text))), Value::String(text.clone()).to_string())
        }
        Arg::One(v) => (FilterValue::One(typed(column, op, v)?), v.to_string()),
        Arg::Two(a, b) => (FilterValue::Two(typed(column, op, a)?, typed(column, op, b)?), format!("[{a}, {b}]")),
        Arg::Many(vs) => {
            if op == Op::NotIn && vs.iter().any(Value::is_null) {
                return Err(Halt::internal(format!(
                    "scope: `{}` not in a list with null lets no row through in SQL; use where_not_null",
                    column.qualified()
                )));
            }
            let list = vs
                .iter()
                .map(|v| typed(column, op, v))
                .collect::<Result<_, _>>()?;
            let shown: Vec<String> = vs.iter().map(Value::to_string).collect();
            (FilterValue::Many(list), format!("({})", shown.join(", ")))
        }
    };
    Ok(FilterCond { field: FilterField::Column(column), op, value, shown })
}

/// The two sides of `IN (SELECT ..)` must hold the same kind of value.
fn compatible(column: Column, select: Column) -> Result<(), Halt> {
    let family = |ty: ColumnType| match ty {
        ColumnType::Integer | ColumnType::BigInt => 1,
        ColumnType::Text | ColumnType::Varchar(_) => 2,
        _ => 0,
    };
    let same = column.ty == select.ty || (family(column.ty) != 0 && family(column.ty) == family(select.ty));
    if same {
        Ok(())
    } else {
        Err(Halt::internal(format!(
            "scope: `{}` ({:?}) cannot be matched against `{}` ({:?})",
            column.qualified(),
            column.ty,
            select.qualified(),
            select.ty
        )))
    }
}

fn typed(column: Column, op: Op, value: &Value) -> Result<SqlValue, Halt> {
    if value.is_null() {
        return Err(Halt::internal(format!(
            "scope: `{}` {} null matches no row; use where_null / where_not_null",
            column.qualified(),
            op.label()
        )));
    }
    to_typed(column, value).map_err(|e| {
        Halt::internal(format!("scope: value {value} does not fit {}: {}", column.qualified(), e.message()))
    })
}
