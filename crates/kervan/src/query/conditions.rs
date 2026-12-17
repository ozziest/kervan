//! `query.parse`: the request's query string → `Conditions`, checked against the endpoint's
//! `QueryRules`.

use sea_query::{Cond, Expr, ExprTrait};

use super::filter::RelatedRows;
use super::rules::{FieldsRule, QueryRules};
use super::{Filter, Order, SelectQuery, parse_filter};
use crate::db::{Backend, Db};
use crate::error::{ApiError, Halt};
use crate::http::Request;
use crate::include::{WithRequest, parse_with};
use crate::schema::{Column, Table};
use crate::scope::Scopes;

/// What the client asked for, after the checks. `before_query` hooks may change `fields`,
/// `sort` and `filter`; Kervan applies them in the next step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conditions {
    /// `?fields=`: the columns to return. `None`: all of them. Kervan still reads whole rows, so
    /// hooks and view maps always see every column; this only shapes the response.
    pub fields: Option<Vec<Column>>,
    /// `?sort=` (or the endpoint's `default_sort`). Kervan always adds the primary key last.
    pub sort: Vec<(Column, Order)>,
    /// `?q=`, already checked against `.filter(..)`. Added to the query as one group in
    /// parentheses, so it cannot widen the framework's or a hook's conditions.
    pub filter: Option<Filter>,
    /// `?with=`: the related rows to load, resolved to the endpoint's includes. A hook may drop
    /// some; it cannot add undeclared ones (loading checks the name).
    pub with: Vec<WithRequest>,
    trashed: bool,
}

impl Conditions {
    /// `?trashed=true` on a `.with_trashed()` endpoint. Read-only: it was applied in `query.base`.
    pub fn trashed(&self) -> bool {
        self.trashed
    }
}

/// What the related filters of this request also require of the related rows (has_many and
/// through, read in `EXISTS`): not soft-deleted (`Resource::soft_delete` of that table), and inside
/// that table's row scope (`Api::scope`). The scopes run here, once per relation used.
pub(crate) async fn related_rows(
    conditions: &Conditions,
    rules: &QueryRules,
    scopes: &Scopes,
    req: &Request,
    db: &Db,
) -> Result<RelatedRows, Halt> {
    let mut out = RelatedRows::default();
    let Some(filter) = &conditions.filter else { return Ok(out) };
    let soft_deletes = rules
        .filters
        .as_ref()
        .map(|f| f.soft_deletes.as_slice())
        .unwrap_or_default();
    for relation in filter.relations().into_iter().filter(|r| r.kind.is_many()) {
        let table = relation.remote.table;
        let mut cond = Cond::all();
        let mut any = false;
        if let Some((_, column)) = soft_deletes.iter().find(|(t, _)| *t == table) {
            cond = cond.add(Expr::col((column.table, column.name)).is_null());
            any = true;
        }
        if let Some(row_scope) = scopes.get(table)
            && let Some((scope, _)) = row_scope
                .run(req, db)
                .await?
                .condition(row_scope.table, db.backend())?
        {
            cond = cond.add(scope);
            any = true;
        }
        if any {
            out.0.push((relation.name, cond));
        }
    }
    Ok(out)
}

/// Adds the client's filter (one parenthesized group, with its joins) to `query`.
pub(crate) fn apply_filter(query: &mut SelectQuery, conditions: &Conditions, backend: Backend, related: &RelatedRows) {
    if let Some(filter) = &conditions.filter {
        for relation in filter.relations().into_iter().filter(|r| !r.kind.is_many()) {
            query.join(relation);
        }
        query.and_group(filter.condition(backend, related), filter.describe());
    }
}

/// `apply_filter`, then the sort, then the primary key (so equal values keep a stable order
/// across pages). Orders a hook added come first.
pub(crate) fn apply(
    query: &mut SelectQuery,
    conditions: &Conditions,
    backend: Backend,
    related: &RelatedRows,
) -> Result<(), Halt> {
    apply_filter(query, conditions, backend, related);
    for (column, order) in &conditions.sort {
        query.order_by(*column, *order)?;
    }
    let pk = query.table().primary_key;
    if !query.is_ordered_by(pk) {
        query.order_by(pk, Order::Asc)?;
    }
    Ok(())
}

/// `--explain` detail of `apply`: `q · ORDER BY name, -created_at, pk`.
pub(crate) fn describe_apply(rules: &QueryRules, sorted: bool) -> String {
    let mut parts = Vec::new();
    if rules.filters.is_some() {
        parts.push("(q)".to_string());
    }
    if sorted {
        let mut order: Vec<String> = Vec::new();
        if !rules.sort_by.is_empty() {
            order.push("sort".to_string());
        }
        if !rules.default_sort.is_empty() {
            let default = rules
                .default_sort
                .iter()
                .map(|(c, o)| if *o == Order::Desc { format!("-{}", c.name) } else { c.name.to_string() })
                .collect::<Vec<_>>()
                .join(", ");
            order.push(format!("default {default}"));
        }
        order.push("pk".to_string());
        parts.push(format!("ORDER BY {}", order.join(" | ")));
    }
    parts.join(" · ")
}

/// Every query parameter Kervan knows. A known one the endpoint did not open is a 400.
const FEATURES: [&str; 5] = ["fields", "sort", "q", "with", "trashed"];

/// Parses `fields`, `sort`, `q` and `trashed`. `pages` is false on endpoints without pages,
/// where `page` and `per_page` are refused too.
pub(crate) fn parse(req: &Request, rules: &QueryRules, table: &Table, pages: bool) -> Result<Conditions, Halt> {
    for name in req.query_names() {
        let open = match name {
            "fields" => rules.fields != FieldsRule::Closed,
            "sort" => !rules.sort_by.is_empty(),
            "q" => rules.filters.is_some(),
            "trashed" => rules.with_trashed,
            "with" => !rules.includes.is_empty(),
            "page" | "per_page" => pages,
            _ => true,
        };
        let known = FEATURES.contains(&name) || name == "page" || name == "per_page";
        if known && !open {
            return Err(bad("query.not_enabled", format!("The `{name}` parameter is not enabled on this endpoint."))
                .param("param", name.to_string())
                .into());
        }
    }
    let mut conditions = Conditions::default();
    if let Some(raw) = req.query_param("fields") {
        conditions.fields = fields(raw, &rules.fields, table)?;
    }
    conditions.sort = match req.query_param("sort") {
        Some(raw) if !raw.trim().is_empty() => sort(raw, &rules.sort_by, table)?,
        _ => rules.default_sort.clone(),
    };
    if let (Some(raw), Some(filters)) = (req.query_param("q"), &rules.filters) {
        conditions.filter = Some(parse_filter(raw, table, filters)?);
    }
    if let Some(raw) = req.query_param("with").filter(|r| !r.trim().is_empty()) {
        conditions.with = parse_with(raw, &rules.includes)?;
    }
    conditions.trashed = rules.with_trashed && req.query_param("trashed").is_some_and(truthy);
    Ok(conditions)
}

/// `true`, `1`, `on`, `yes` (any case).
fn truthy(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "on" | "yes")
}

/// `id,name`. Empty or `*`: every column.
fn fields(raw: &str, rule: &FieldsRule, table: &Table) -> Result<Option<Vec<Column>>, Halt> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "*" {
        return Ok(None);
    }
    let mut picked = Vec::new();
    for name in raw.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let column = table
            .find(name)
            .ok_or_else(|| bad("fields.unknown", "`fields` names a column the table does not have."))?;
        let allowed = match rule {
            FieldsRule::Any => true,
            FieldsRule::List(list) => list.contains(&column),
            FieldsRule::Closed => false,
        };
        if !allowed {
            return Err(bad(
                "fields.not_allowed",
                format!("The field `{}` cannot be selected on this endpoint.", column.name),
            )
            .param("field", column.name)
            .into());
        }
        if !picked.contains(&column) {
            picked.push(column);
        }
    }
    Ok(Some(picked))
}

/// `name,-created_at`: `-` descending, `+` or nothing ascending.
fn sort(raw: &str, allowed: &[Column], table: &Table) -> Result<Vec<(Column, Order)>, Halt> {
    let mut out: Vec<(Column, Order)> = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|i| !i.is_empty()) {
        let (name, order) = match item.strip_prefix('-') {
            Some(name) => (name, Order::Desc),
            None => (item.strip_prefix('+').unwrap_or(item), Order::Asc),
        };
        let column = table
            .find(name)
            .ok_or_else(|| bad("sort.unknown", "`sort` names a column the table does not have."))?;
        if !allowed.contains(&column) {
            let list: Vec<&str> = allowed.iter().map(|c| c.name).collect();
            return Err(bad(
                "sort.not_allowed",
                format!("Sorting by `{}` is not allowed. Allowed: {}", column.name, list.join(", ")),
            )
            .param("field", column.name)
            .param("allowed", list)
            .into());
        }
        if out.iter().any(|(c, _)| *c == column) {
            return Err(bad("sort.duplicate", format!("`{}` is sorted twice.", column.name))
                .param("field", column.name)
                .into());
        }
        out.push((column, order));
    }
    Ok(out)
}

fn bad(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::bad_request(code, message)
}
