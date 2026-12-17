//! Small building blocks shared by the handlers.

use serde_json::Value;

use crate::context::EndpointInfo;
use crate::db::Db;
use crate::error::{ApiError, Halt};
use crate::hooks::{Deferred, Detach, Slot};
use crate::http::{Request, Response};
use crate::parents::{self, Parent, ParentLink};
use crate::query::SelectQuery;
use crate::record::Record;
use crate::schema::{Column, ColumnType, Table};
use crate::scope::Scopes;
use crate::trace;
use crate::value::{SqlValue, to_typed};
use crate::view::Presenter;

/// What a handler returns to the wrapper: the response plus the commit events to start after a
/// successful commit.
pub struct Outcome {
    pub response: Response,
    pub after_commit: Option<Deferred>,
    /// The primary keys of the rows a writing endpoint changed, for `.sync_search(..)`.
    pub written: Vec<Value>,
}

/// One line of `--explain`: the recorded label and a human-readable detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub label: String,
    pub detail: String,
}

impl Step {
    pub fn new(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { label: label.into(), detail: detail.into() }
    }
}

/// Records a step label (see `trace`).
pub(crate) fn step(label: &str) {
    trace::step(label);
}

/// `--explain` lines for a slot's hooks and events.
pub(crate) fn slot_steps<C: Detach>(slot: &Slot<C>) -> Vec<Step> {
    slot.step_names()
        .into_iter()
        .map(|label| Step::new(label, ""))
        .collect()
}

/// Reads the item id from the path and checks it against the primary key type.
/// `abc` for a numeric key → `400 param.unacceptable`.
pub(crate) fn parse_id(req: &Request, endpoint: &EndpointInfo) -> Result<Value, Halt> {
    parse_param(req, endpoint.id_param, endpoint.table.primary_key)
}

/// `400 param.unacceptable`: a path parameter that does not fit its column. Names the parameter,
/// never echoes the value.
pub(crate) fn unacceptable_param(name: &str) -> ApiError {
    ApiError::bad_request("param.unacceptable", format!("The `{name}` path parameter is not acceptable."))
        .param("param", name.to_string())
}

/// `404 item.not_found` on `table`.
pub(crate) fn not_found_on(table: &str) -> ApiError {
    ApiError::not_found("item.not_found", format!("The item is not found on {table}."))
        .param("table", table.to_string())
}

/// Reads path parameter `name` as a value of `column`'s type (numbers for integer columns).
pub(crate) fn parse_param(req: &Request, name: &str, column: Column) -> Result<Value, Halt> {
    let raw = req
        .param(name)
        .ok_or_else(|| Halt::internal(format!("route has no `{name}` path parameter")))?;
    let unacceptable = || Halt::from(unacceptable_param(name));
    let value = match column.ty {
        ColumnType::Integer | ColumnType::BigInt => Value::from(raw.parse::<i64>().map_err(|_| unacceptable())?),
        _ => Value::from(raw),
    };
    to_typed(column, &value).map_err(|_| unacceptable())?;
    Ok(value)
}

/// Whether a query sees soft-deleted rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deleted {
    /// The default: `WHERE deleted_at IS NULL` when the resource has soft delete.
    Hidden,
    /// `force_delete`: no soft delete filter.
    Included,
}

/// `SELECT .. FROM table`, plus the parent link (`user_id = {user_id}`) of a nested resource,
/// plus `deleted_at IS NULL` when the resource has soft delete and `deleted` is `Hidden`.
/// Hooks add their conditions to this query; they cannot remove these.
pub(crate) fn base_query(
    endpoint: &EndpointInfo,
    deleted: Deleted,
    parent: Option<&ParentLink>,
    scope: &[(Column, Value)],
) -> Result<SelectQuery, Halt> {
    let mut query = SelectQuery::new(endpoint.table);
    // A `through` resource: the rows linked to the parent, so the parent link is a pivot column.
    if let Some(relation) = endpoint.through {
        query.through(relation)?;
    }
    for (column, value) in scope {
        query.where_eq(*column, value.clone())?;
    }
    if let Some(link) = parent {
        for (column, value) in link.equalities() {
            query.where_eq(column, value)?;
        }
    }
    if let (Some(column), Deleted::Hidden) = (endpoint.soft_delete, deleted) {
        query.where_null(column)?;
    }
    Ok(query)
}

/// `base_query` + `WHERE pk = id`
pub(crate) fn item_query(
    endpoint: &EndpointInfo,
    id: Value,
    deleted: Deleted,
    parent: Option<&ParentLink>,
    scope: &[(Column, Value)],
) -> Result<SelectQuery, Halt> {
    let mut query = base_query(endpoint, deleted, parent, scope)?;
    query.where_eq(endpoint.table.primary_key, id)?;
    Ok(query)
}

/// `--explain` detail of `base_query`, e.g. `WHERE pk = {id} AND user_id = {user_id} AND deleted_at IS NULL`.
pub(crate) fn base_detail(
    endpoint: &EndpointInfo,
    deleted: Deleted,
    parents: &[Parent],
    conditions: &[&str],
    scope: &[(Column, Value)],
) -> String {
    let mut parts: Vec<String> = conditions.iter().map(|c| c.to_string()).collect();
    parts.extend(
        scope
            .iter()
            .map(|(column, value)| format!("{} = {value}", column.name)),
    );
    if let Some(parent) = parents.last()
        && let (Some(link), Some(param)) = (parent.link, parent.param)
    {
        parts.push(match endpoint.through {
            Some(_) => format!("{} = {{{param}}}", link.qualified()),
            None => format!("{} = {{{param}}}", link.name),
        });
        parts.extend(parent.link_fixed().map(|eq| match endpoint.through {
            Some(_) => eq.describe(),
            None => eq.describe_name(),
        }));
    }
    if let (Some(column), Deleted::Hidden) = (endpoint.soft_delete, deleted) {
        parts.push(format!("{} IS NULL", column.name));
    }
    let join = endpoint
        .through
        .and_then(|r| r.pivot)
        .map(|p| format!("JOIN {} ", p.table()))
        .unwrap_or_default();
    if parts.is_empty() { join.trim_end().to_string() } else { format!("{join}WHERE {}", parts.join(" AND ")) }
}

/// Step `parents.check` of a nested resource (nothing for a top-level one).
pub(crate) async fn check_parents(
    db: &Db,
    req: &Request,
    parents: &[Parent],
    scopes: &Scopes,
) -> Result<Option<ParentLink>, Halt> {
    if parents.is_empty() {
        return Ok(None);
    }
    step("parents.check");
    parents::check(db, req, parents, scopes).await
}

/// `--explain` lines of `check_parents` (with the scopes of the parent tables).
pub(crate) fn parents_steps(parents: &[Parent], scopes: &Scopes) -> Vec<Step> {
    if parents.is_empty() {
        return Vec::new();
    }
    let mut steps = vec![Step::new("parents.check", parents::describe(parents))];
    for parent in parents {
        steps.extend(scopes.steps(parent.key.table));
    }
    steps
}

/// Step `> scope <fn>`: the table's row scope (`Api::scope`), added to the endpoint's query.
/// Nothing when the table has none. Runs after the `before_query` hooks, so none can take it
/// away; a hook that put a query of another table there gets a 500.
pub(crate) async fn scope_query(
    scopes: &Scopes,
    table: &'static Table,
    req: &Request,
    db: &Db,
    query: &mut SelectQuery,
) -> Result<Option<crate::scope::Scope>, Halt> {
    let scope = crate::scope::resolve(scopes, table.name, req, db).await?;
    if let Some(scope) = &scope {
        scope.narrow(query, db.backend())?;
    }
    Ok(scope)
}

/// The first row of `query`, or `404 "The item is not found on <table>."`.
pub(crate) async fn find(db: &Db, query: &SelectQuery) -> Result<Record, Halt> {
    db.first(query)
        .await?
        .ok_or_else(|| not_found_on(query.table().name).into())
}

/// The primary key of a loaded row, as a SQL value (for UPDATE/DELETE).
pub(crate) fn pk_value(table: &Table, item: &Record) -> Result<SqlValue, Halt> {
    let pk = table.primary_key;
    let value = item
        .get(pk)
        .ok_or_else(|| Halt::internal(format!("loaded row has no {}", pk.qualified())))?;
    to_typed(pk, value).map_err(|e| Halt::internal(format!("primary key of loaded row is invalid: {}", e.message())))
}

/// `form.fillable` detail: the columns, and whether unknown keys are a 400.
pub(crate) fn fillable_detail(form: &crate::form::Form) -> String {
    let columns = columns_list(form.fillable_columns());
    if form.rejects_unknown() { format!("{columns} · unknown keys → 400") } else { columns }
}

pub(crate) fn columns_list(columns: &[crate::schema::Column]) -> String {
    if columns.is_empty() {
        "(none: empty form)".to_string()
    } else {
        columns
            .iter()
            .map(|c| c.name)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Step `view`: the output shape of one row (nothing to do without a view or app maps).
/// Runs after every hook, on the response only.
pub(crate) fn present(
    presenter: &Presenter,
    record: &Record,
    req: &Request,
    fields: Option<&[Column]>,
) -> Result<Value, Halt> {
    if presenter.is_empty() {
        return Ok(record.to_json());
    }
    step("view");
    Ok(presenter.apply(record.clone(), req, fields)?.into_json())
}

/// Step `view` for many rows.
pub(crate) fn present_all(
    presenter: &Presenter,
    records: &[Record],
    req: &Request,
    fields: Option<&[Column]>,
) -> Result<Vec<Record>, Halt> {
    if presenter.is_empty() {
        return Ok(records.to_vec());
    }
    step("view");
    presenter.apply_all(records, req, fields)
}

/// Step `policy.can` (only with `.can([..])`): for each row, the policy's answer for each action,
/// as `{"update": true, "delete": false}`. Asked on the rows as stored (before the view).
pub(crate) async fn can_answers(
    policies: &crate::policy::Policies,
    actions: &[crate::policy::Action],
    table: &str,
    req: &Request,
    db: &Db,
    rows: &[Record],
) -> Result<Vec<Value>, Halt> {
    if actions.is_empty() {
        return Ok(Vec::new());
    }
    step("policy.can");
    let Some(policy) = policies.get(table) else { return Ok(Vec::new()) };
    let mut answers = Vec::with_capacity(rows.len());
    for row in rows {
        let mut map = serde_json::Map::new();
        for action in actions {
            map.insert(action.as_str().to_string(), Value::Bool(policy.allows(req, db, *action, row).await?));
        }
        answers.push(Value::Object(map));
    }
    Ok(answers)
}

/// Puts each answer of `can_answers` on its row of the response as `_can`.
pub(crate) fn attach_can(rows: &mut [Record], answers: Vec<Value>) {
    for (row, answer) in rows.iter_mut().zip(answers) {
        row.set_extra("_can", answer);
    }
}

/// `--explain` line of `.can([..])`.
pub(crate) fn can_steps(actions: &[crate::policy::Action]) -> Vec<Step> {
    if actions.is_empty() {
        return Vec::new();
    }
    let names: Vec<&str> = actions.iter().map(|a| a.as_str()).collect();
    vec![Step::new("policy.can", format!("_can: {} (the policy's rules, per row)", names.join(", ")))]
}

/// `--explain` line of `present`.
pub(crate) fn view_steps(presenter: &Presenter) -> Vec<Step> {
    if presenter.is_empty() { Vec::new() } else { vec![Step::new("view", presenter.describe())] }
}

/// Step `include.load` (only on endpoints with `.include(..)`; loads what `?with=` asked for).
pub(crate) async fn load_includes(
    db: &Db,
    req: &Request,
    rules: &crate::query::QueryRules,
    with: &[crate::include::WithRequest],
    rows: &mut [Record],
) -> Result<(), Halt> {
    if rules.includes.is_empty() {
        return Ok(());
    }
    step("include.load");
    crate::include::load(db, req, &rules.includes, with, rows).await
}

/// `--explain` line of `load_includes`.
pub(crate) fn include_steps(rules: &crate::query::QueryRules) -> Vec<Step> {
    if rules.includes.is_empty() {
        return Vec::new();
    }
    let detail = rules
        .includes
        .iter()
        .map(crate::include::Include::describe)
        .collect::<Vec<_>>()
        .join(" · ");
    let mut steps = vec![Step::new("include.load", format!("one IN (..) query per requested relation: {detail}"))];
    include_scope_steps(&rules.includes, &mut steps);
    steps
}

/// The row scopes the includes' queries get (`Api::scope`), nested ones included.
fn include_scope_steps(includes: &[crate::include::Include], steps: &mut Vec<Step>) {
    for include in includes {
        let table = include.view.table.name;
        if let Some(scope) = include.row_scopes.get(table) {
            steps.push(Step::new(scope.label(), format!("narrows ?with={} ({table})", include.name())));
        }
        include_scope_steps(&include.children, steps);
    }
}

/// Adds the `ETag` header of `row` when the resource has `.version(..)`.
pub(crate) fn with_etag(
    response: Response,
    version: Option<&crate::etag::Version>,
    table: &Table,
    row: &Record,
) -> Response {
    match version.and_then(|v| v.etag(table, row)) {
        Some(etag) => response.header("etag", etag),
        None => response,
    }
}

/// `--explain` line of the `If-Match` check (writes of a resource with `.version(..)`).
pub(crate) fn precondition_steps(info: &EndpointInfo) -> Vec<Step> {
    info.version
        .map(|v| vec![Step::new("precondition.check", v.describe())])
        .unwrap_or_default()
}
