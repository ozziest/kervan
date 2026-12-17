use axum::http::StatusCode;
use sea_query::{Expr, ExprTrait, Query};
use serde_json::{Value, json};

use super::shared::{Outcome, Step, check_parents, not_found_on, parents_steps, parse_id, slot_steps, step};
use crate::context::{BeforeLink, EndpointInfo, ResourceCtx};
use crate::endpoints::{Link, LinkAction};
use crate::error::{ApiError, Halt};
use crate::http::Response;
use crate::i18n::Message;
use crate::query::SelectQuery;
use crate::schema::{Column, Pivot, Relation};
use crate::value::{SqlValue, to_typed};

/// `POST /{path}` (attach), `DELETE /{path}/{id}` (detach), `PUT /{path}` (sync) of a resource
/// opened with `.through(relation)`. Writes rows of the pivot table only. Always one transaction.
///
/// 0. `parents.check`  → 404 (the last parent is the one the links belong to)
/// 1. `link.ids`       attach, sync: body `{"ids": [..]}` → 400; detach: `{id}` from the path
/// 2. `link.current`   the rows linked now: FROM table JOIN pivot WHERE pivot.local = {parent}
///    [AND deleted_at IS NULL] [AND row scope]; only these can be detached
///    detach: a row not linked → 404
/// 3. ▸ before_link    ctx: BeforeLink (`linked`, `attach`, `detach`, `values`)
/// 4. `link.check`     every id of `attach` is a row the client may see → 400 `{ errors: { ids } }`
/// 5. `link.write`     DELETE FROM pivot WHERE local = {parent} AND remote IN (detach);
///    INSERT INTO pivot (local, remote, values..) one row per attach
/// 6. ▸ after_link     ctx: AfterLink
/// 7. respond: attach 200 `{ attached }`, sync 200 `{ attached, detached }`, detach 204
pub async fn link<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &Link<S>) -> Result<Outcome, Halt> {
    let info = ctx.endpoint;
    let (relation, pivot) = through(&info)?;

    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes)
        .await?
        .ok_or_else(|| Halt::internal("a through resource without a parent passed the build checks"))?;

    step("link.ids");
    let wanted = match cfg.action {
        LinkAction::Detach => vec![parse_id(&ctx.req, &info)?],
        LinkAction::Attach | LinkAction::Sync => ids(ctx.req.body(), relation.remote, cfg.max_ids)?,
    };

    step("link.current");
    // Once per request: the same rows count as visible when reading the links and when checking.
    let scope = crate::scope::resolve(&cfg.common.row_scopes, info.table.name, &ctx.req, &ctx.db).await?;
    let mut current = visible(&info, scope.as_ref(), ctx.db.backend())?;
    current.through(relation)?;
    current.where_eq(pivot.local, parent.value.clone())?;
    let linked = keys(&ctx.db.all(&current).await?, relation.remote);

    let (attach, detach) = match cfg.action {
        LinkAction::Attach => (missing(&wanted, &linked), Vec::new()),
        LinkAction::Detach => {
            if !contains(&linked, &wanted[0]) {
                return Err(not_found_on(info.table.name).into());
            }
            (Vec::new(), wanted)
        }
        LinkAction::Sync => (missing(&wanted, &linked), missing(&linked, &wanted)),
    };

    let ctx = BeforeLink {
        req: ctx.req,
        db: ctx.db,
        state: ctx.state,
        endpoint: info,
        parent: parent.value,
        linked,
        attach,
        detach,
        values: Vec::new(),
    };
    let ctx = cfg.before_link.run(ctx).await?;

    step("link.check");
    let attach = dedup(&ctx.attach);
    let detach = dedup(&ctx.detach);
    if let Some(stray) = detach.iter().find(|id| !contains(&ctx.linked, id)) {
        return Err(Halt::internal(format!("before_link: detach holds {stray}, which is not linked")));
    }
    if let Some(again) = attach
        .iter()
        .find(|id| contains(&ctx.linked, id) && !contains(&detach, id))
    {
        return Err(Halt::internal(format!("before_link: attach holds {again}, which is already linked")));
    }
    if !attach.is_empty() {
        let typed = typed_all(relation.remote, &attach)?;
        let mut query = visible(&info, scope.as_ref(), ctx.db.backend())?;
        query.where_in(relation.remote, typed)?;
        // A row of another type (`.where_eq(..)` on this table) cannot be linked.
        for eq in relation.remote_fixed() {
            query.where_eq(eq.column, eq.json())?;
        }
        let found = keys(&ctx.db.all(&query).await?, relation.remote);
        if attach.iter().any(|id| !contains(&found, id)) {
            return Err(ApiError::validation(vec![(
                "ids".to_string(),
                vec![Message::new("reference").with("field", "ids")],
            )])
            .into());
        }
    }
    let values = pivot_values(relation, pivot, &ctx.values)?;

    step("link.write");
    let parent_key = typed_one(pivot.local, &ctx.parent)?;
    if !detach.is_empty() {
        let mut stmt = Query::delete();
        stmt.from_table(pivot.table())
            .and_where(Expr::col((pivot.table(), pivot.local.name)).eq(parent_key.clone()))
            .and_where(Expr::col((pivot.table(), pivot.remote.name)).is_in(typed_all(pivot.remote, &detach)?));
        // Only this relation's pivot rows (`.pivot_where_eq(..)`): a shared pivot keeps the others.
        for eq in relation.pivot_fixed() {
            stmt.and_where(Expr::col((eq.column.table, eq.column.name)).eq(eq.sql()));
        }
        ctx.db.execute(&stmt).await?;
    }
    if !attach.is_empty() {
        let mut stmt = Query::insert();
        stmt.into_table(pivot.table());
        let mut columns = vec![pivot.local.name, pivot.remote.name];
        columns.extend(values.iter().map(|(c, _)| c.name));
        stmt.columns(columns);
        for id in &attach {
            let mut row = vec![Expr::val(parent_key.clone()), Expr::val(typed_one(pivot.remote, id)?)];
            row.extend(values.iter().map(|(_, v)| Expr::val(v.clone())));
            stmt.values(row)
                .map_err(|e| Halt::internal(format!("cannot build INSERT: {e}")))?;
        }
        ctx.db.execute(&stmt).await?;
    }

    let ctx = cfg.after_link.run(ctx.into_after(attach, detach)).await?;

    let response = match cfg.action {
        LinkAction::Detach => Response::no_content(),
        LinkAction::Attach => Response::json(StatusCode::OK, json!({ "attached": ctx.attached })),
        LinkAction::Sync => {
            Response::json(StatusCode::OK, json!({ "attached": ctx.attached, "detached": ctx.detached }))
        }
    };
    Ok(Outcome { response, after_commit: cfg.common.commit_events.defer(&ctx), written: Vec::new() })
}

/// The steps of a link endpoint for this config, in order.
pub fn describe_link<S: Send + Sync + 'static>(cfg: &Link<S>, info: &EndpointInfo) -> Vec<Step> {
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    let (Some(relation), Some(pivot)) = (info.through, info.through.and_then(|r| r.pivot)) else {
        return steps;
    };
    let ids = match cfg.action {
        LinkAction::Detach => format!("{} = {{{}}}", relation.remote.name, info.id_param),
        _ => format!("body {{\"ids\": [..]}}, at most {}", cfg.max_ids),
    };
    steps.push(Step::new("link.ids", ids));
    let mut current =
        format!("{} JOIN {} WHERE {} = {{parent}}", info.table.name, pivot.table(), pivot.local.qualified());
    if let Some(column) = info.soft_delete {
        current.push_str(&format!(" AND {} IS NULL", column.name));
    }
    steps.push(Step::new("link.current", current));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    steps.extend(slot_steps(&cfg.before_link));
    steps.push(Step::new("link.check", format!("attach ids are {} rows the client may see → 400", info.table.name)));
    let write = match cfg.action {
        LinkAction::Attach => format!("INSERT INTO {}", pivot.table()),
        LinkAction::Detach => format!("DELETE FROM {}", pivot.table()),
        LinkAction::Sync => format!("DELETE FROM {} + INSERT INTO {}", pivot.table(), pivot.table()),
    };
    steps.push(Step::new("link.write", write));
    steps.extend(slot_steps(&cfg.after_link));
    steps
}

fn through(info: &EndpointInfo) -> Result<(Relation, Pivot), Halt> {
    info.through
        .and_then(|r| r.pivot.map(|p| (r, p)))
        .ok_or_else(|| Halt::internal("a link endpoint on a resource without .through(..) passed the build checks"))
}

/// The rows of the resource's table the client may see: not soft-deleted, inside the row scope.
fn visible(
    info: &EndpointInfo,
    scope: Option<&crate::scope::Scope>,
    backend: crate::db::Backend,
) -> Result<SelectQuery, Halt> {
    let mut query = SelectQuery::new(info.table);
    if let Some(column) = info.soft_delete {
        query.where_null(column)?;
    }
    if let Some(scope) = scope {
        scope.narrow(&mut query, backend)?;
    }
    Ok(query)
}

/// `{"ids": [..]}`: each a value of `column`'s type, at most `max`.
fn ids(body: &Value, column: Column, max: usize) -> Result<Vec<Value>, Halt> {
    let invalid =
        || Halt::from(ApiError::bad_request("link.ids", "The body must be {\"ids\": [..]} with the keys to link."));
    let list = body
        .get("ids")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if body.as_object().is_some_and(|o| o.len() != 1) {
        return Err(invalid());
    }
    if list.len() > max {
        return Err(ApiError::bad_request("link.too_many", format!("At most {max} ids may be sent at once."))
            .param("max", max)
            .into());
    }
    for id in list {
        if id.is_null() || to_typed(column, id).is_err() {
            return Err(invalid());
        }
    }
    Ok(dedup(list))
}

fn keys(rows: &[crate::record::Record], column: Column) -> Vec<Value> {
    rows.iter().filter_map(|r| r.get(column).cloned()).collect()
}

/// Keys compare by value, whatever JSON shape they came in (`10` and `10` from two sources).
pub(crate) fn same(a: &Value, b: &Value) -> bool {
    a == b || a.to_string().trim_matches('"') == b.to_string().trim_matches('"')
}

fn contains(list: &[Value], id: &Value) -> bool {
    list.iter().any(|v| same(v, id))
}

/// The items of `from` that `other` does not have, in order.
fn missing(from: &[Value], other: &[Value]) -> Vec<Value> {
    from.iter()
        .filter(|v| !contains(other, v))
        .cloned()
        .collect()
}

pub(crate) fn dedup(list: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for v in list {
        if !contains(&out, v) {
            out.push(v.clone());
        }
    }
    out
}

pub(crate) fn typed_one(column: Column, value: &Value) -> Result<SqlValue, Halt> {
    to_typed(column, value)
        .map_err(|e| Halt::internal(format!("link: {value} does not fit {}: {}", column.qualified(), e.message())))
}

pub(crate) fn typed_all(column: Column, values: &[Value]) -> Result<Vec<SqlValue>, Halt> {
    values.iter().map(|v| typed_one(column, v)).collect()
}

/// `ctx.values`, typed: columns of the pivot table other than its two link columns and its fixed
/// columns; then the relation's fixed columns (`.pivot_where_eq(..)`), which every pivot row gets.
fn pivot_values(relation: Relation, pivot: Pivot, values: &[(Column, Value)]) -> Result<Vec<(Column, SqlValue)>, Halt> {
    let mut out = values
        .iter()
        .map(|(column, value)| {
            if column.table != pivot.table()
                || *column == pivot.local
                || *column == pivot.remote
                || relation.fixed.contains(*column)
            {
                return Err(Halt::internal(format!(
                    "before_link: ctx.set({}) must name a column of {} other than its two link columns and its fixed columns",
                    column.qualified(),
                    pivot.table()
                )));
            }
            Ok((*column, typed_one(*column, value)?))
        })
        .collect::<Result<Vec<_>, Halt>>()?;
    out.extend(relation.pivot_fixed().map(|eq| (eq.column, eq.sql())));
    Ok(out)
}
