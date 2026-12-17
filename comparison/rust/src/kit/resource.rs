//! Building blocks the table files share: path ids, lists, finding one row.

use sea_query::SelectStatement;
use serde_json::{Value, json};

use super::db::{Conn, col, pk, select_all};
use super::error::{ApiError, ApiResult};
use super::query::{ListRules, apply_sort, pagination, parse};
use super::request::Req;
use super::validation::Form;
use super::views::{View, load_includes, present};
use crate::schema::Table;

/// A path id: an integer, or 400.
pub fn parse_id(raw: &str) -> ApiResult<i64> {
    raw.parse::<i64>()
        .map_err(|_| ApiError::bad_request(format!("Unacceptable parameter: {raw}")))
}

/// Conditions an endpoint always adds to its query.
pub type Scope = dyn Fn(&mut SelectStatement) + Sync;

pub struct ListOptions<'a> {
    pub table: &'static Table,
    pub rules: &'a ListRules,
    pub view: View,
    pub soft_delete: Option<&'static str>,
    /// Conditions the endpoint always adds (the parent link, `published = true`).
    pub scope: &'a Scope,
}

impl<'a> ListOptions<'a> {
    pub fn new(table: &'static Table, rules: &'a ListRules) -> Self {
        Self { table, rules, view: View::default(), soft_delete: None, scope: &|_| {} }
    }
}

/// One page: `{ data, pagination }`. The client's filter is ANDed with the endpoint's scope.
pub async fn list_page(mut conn: Conn<'_>, req: &Req, o: ListOptions<'_>) -> ApiResult<Value> {
    let c = parse(&req.query, o.rules, o.table)?;
    let mut stmt = select_all(o.table);
    (o.scope)(&mut stmt);
    if let Some(column) = o.soft_delete {
        stmt.and_where(col(o.table.name, column).is_null());
    }
    if let Some(filter) = &c.filter {
        filter.apply(&mut stmt, &conn, o.table)?;
    }
    let total = conn.count(&stmt).await?;
    apply_sort(&mut stmt, &c.sort, o.table);
    stmt.limit(c.per_page)
        .offset((c.page - 1).saturating_mul(c.per_page));
    let rows = conn.select(o.table, &stmt).await?;
    let mut data: Vec<Form> = rows
        .iter()
        .map(|r| present(r, &o.view, c.fields.as_deref()))
        .collect();
    load_includes(&mut conn, req, &c.with, &rows, &mut data).await?;
    Ok(json!({ "data": data, "pagination": pagination(total as u64, &c, rows.len()) }))
}

/// The row with this id that passes `scope`, or 404.
pub async fn find_or_404(
    conn: &mut Conn<'_>,
    table: &'static Table,
    id: i64,
    soft_delete: Option<&'static str>,
    scope: &Scope,
) -> ApiResult<Form> {
    let mut stmt = select_all(table);
    stmt.and_where(pk(id).into());
    scope(&mut stmt);
    if let Some(column) = soft_delete {
        stmt.and_where(col(table.name, column).is_null());
    }
    conn.first(table, &stmt)
        .await?
        .ok_or_else(|| ApiError::not_found(table.name))
}

/// GET one row, with `?with=` includes.
pub async fn show_item(
    mut conn: Conn<'_>,
    req: &Req,
    row: Form,
    table: &'static Table,
    rules: &ListRules,
) -> ApiResult<Value> {
    let c = parse(&req.query, rules, table)?;
    let mut out = [present(&row, &View::default(), None)];
    load_includes(&mut conn, req, &c.with, &[row], &mut out).await?;
    let [out] = out;
    Ok(Value::Object(out))
}
