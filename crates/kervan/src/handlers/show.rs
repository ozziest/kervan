use axum::http::StatusCode;

use super::shared::{
    Deleted, Outcome, Step, base_detail, can_answers, can_steps, check_parents, find, include_steps, item_query,
    load_includes, parents_steps, parse_id, present, scope_query, slot_steps, step, view_steps, with_etag,
};
use crate::context::{EndpointInfo, ResourceCtx, ShowQuery};
use crate::endpoints::Show;
use crate::error::Halt;
use crate::http::Response;
use crate::query;

/// `GET /{path}/{id}`
///
/// 0. `parents.check` [Resource::under] → 404
/// 1. `query.parse`   fields, q, trashed [if opened]; anything not opened → 400
/// 2. `query.base`    WHERE pk = {id} [AND parent link] [AND deleted_at IS NULL (unless trashed)] (id checked → 400)
/// 3. ▸ before_query  ctx: ShowQuery (`ctx.conditions` can still change)
/// 4. `query.find`    + (q); → 404 "The item is not found on <table>."
///    `include.load`  [.include] one IN (..) query per relation in `?with=`
/// 5. ▸ after_query   ctx: ShowResult
/// 6. `view`          [.view | Resource::view | Api::map_records | fields]
/// 7. respond 200 with the item
pub async fn show<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &Show<S>) -> Result<Outcome, Halt> {
    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("query.parse");
    let conditions = query::parse(&ctx.req, &cfg.query, ctx.endpoint.table, false)?;

    step("query.base");
    let id = parse_id(&ctx.req, &ctx.endpoint)?;
    let deleted = if conditions.trashed() { Deleted::Included } else { Deleted::Hidden };
    let query = item_query(&ctx.endpoint, id, deleted, parent.as_ref(), &cfg.common.scope)?;

    let ctx = ShowQuery { req: ctx.req, db: ctx.db, state: ctx.state, endpoint: ctx.endpoint, query, conditions };
    let mut ctx = cfg.before_query.run(ctx).await?;
    // After the hooks, so none can take it away (a hook that replaced `ctx.query` still gets it).
    scope_query(&cfg.common.row_scopes, ctx.endpoint.table, &ctx.req, &ctx.db, &mut ctx.query).await?;

    step("query.find");
    let mut query = ctx.query.clone();
    let related = query::related_rows(&ctx.conditions, &cfg.query, &cfg.common.row_scopes, &ctx.req, &ctx.db).await?;
    query::apply_filter(&mut query, &ctx.conditions, ctx.db.backend(), &related);
    let mut item = find(&ctx.db, &query).await?;
    load_includes(&ctx.db, &ctx.req, &cfg.query, &ctx.conditions.with, std::slice::from_mut(&mut item)).await?;

    let ctx = cfg.after_query.run(ctx.into_result(item)).await?;

    let answers: Vec<serde_json::Value> = can_answers(
        &cfg.common.policies,
        &cfg.common.can,
        ctx.endpoint.table.name,
        &ctx.req,
        &ctx.db,
        std::slice::from_ref(&ctx.item),
    )
    .await?;
    let mut body = present(&cfg.common.presenter, &ctx.item, &ctx.req, ctx.conditions.fields.as_deref())?;
    if let (Some(answer), serde_json::Value::Object(object)) = (answers.into_iter().next(), &mut body) {
        object.insert("_can".to_string(), answer);
    }
    // `If-None-Match` → 304 is decided by the wrapper, so it works for a cached response too.
    let response =
        with_etag(Response::json(StatusCode::OK, body), ctx.endpoint.version.as_ref(), ctx.endpoint.table, &ctx.item);
    Ok(Outcome { response, after_commit: cfg.common.commit_events.defer(&ctx), written: Vec::new() })
}

/// The steps of `show` for this config, in order.
pub fn describe_show<S: Send + Sync + 'static>(cfg: &Show<S>, info: &EndpointInfo) -> Vec<Step> {
    let parse = cfg.query.describe();
    let parse = if parse.is_empty() { "no query features".to_string() } else { parse.join(" · ") };
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("query.parse", parse));
    steps.push(Step::new("query.base", base_detail(info, Deleted::Hidden, parents, &["pk = {id}"], &cfg.common.scope)));
    steps.extend(slot_steps(&cfg.before_query));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    let filter = query::describe_apply(&cfg.query, false);
    let find = if filter.is_empty() { "LIMIT 1 → 404".to_string() } else { format!("{filter} · LIMIT 1 → 404") };
    steps.push(Step::new("query.find", find));
    steps.extend(include_steps(&cfg.query));
    steps.extend(slot_steps(&cfg.after_query));
    steps.extend(can_steps(&cfg.common.can));
    steps.extend(view_steps(&cfg.common.presenter));
    if let Some(v) = info.version {
        steps.push(Step::new("etag", format!("ETag of {} · If-None-Match → 304", v.column.name)));
    }
    steps
}
