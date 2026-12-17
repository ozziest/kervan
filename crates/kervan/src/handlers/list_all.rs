use axum::http::StatusCode;

use super::shared::{
    Deleted, Outcome, Step, attach_can, base_detail, base_query, can_answers, can_steps, check_parents, include_steps,
    load_includes, parents_steps, present_all, scope_query, slot_steps, step, view_steps,
};
use crate::context::{EndpointInfo, ListQuery, ResourceCtx};
use crate::endpoints::ListAll;
use crate::error::Halt;
use crate::http::Response;
use crate::query;
use crate::record::Record;

/// `GET /{path}/all`
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `query.parse`     fields, sort, q, trashed [if opened]; `page`/`per_page` and anything not opened → 400
/// 2. `query.base`      FROM table [WHERE parent link AND deleted_at IS NULL (unless trashed)]
/// 3. ▸ before_query    ctx: ListQuery (`page: None`; `ctx.conditions` can still change)
/// 4. `query.all`       + (q) + ORDER BY sort, pk; every matching row, no LIMIT
///    `include.load`    [.include] one IN (..) query per relation in `?with=`
/// 5. ▸ after_query     ctx: AllResult
/// 6. `view`            [.view | Resource::view | Api::map_records | fields]
/// 7. respond 200 with an array
pub async fn list_all<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &ListAll<S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;
    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("query.parse");
    let conditions = query::parse(&ctx.req, &cfg.query, table, false)?;

    step("query.base");
    let deleted = if conditions.trashed() { Deleted::Included } else { Deleted::Hidden };
    let query = base_query(&ctx.endpoint, deleted, parent.as_ref(), &cfg.common.scope)?;

    let ctx =
        ListQuery { req: ctx.req, db: ctx.db, state: ctx.state, endpoint: ctx.endpoint, query, page: None, conditions };
    let mut ctx = cfg.before_query.run(ctx).await?;
    // After the hooks, so none can take it away (a hook that replaced `ctx.query` still gets it).
    scope_query(&cfg.common.row_scopes, ctx.endpoint.table, &ctx.req, &ctx.db, &mut ctx.query).await?;

    step("query.all");
    let mut query = ctx.query.clone();
    let related = query::related_rows(&ctx.conditions, &cfg.query, &cfg.common.row_scopes, &ctx.req, &ctx.db).await?;
    query::apply(&mut query, &ctx.conditions, ctx.db.backend(), &related)?;
    let mut rows = ctx.db.all(&query).await?;
    load_includes(&ctx.db, &ctx.req, &cfg.query, &ctx.conditions.with, &mut rows).await?;

    let ctx = cfg.after_query.run(ctx.into_all(rows)).await?;

    let answers =
        can_answers(&cfg.common.policies, &cfg.common.can, ctx.endpoint.table.name, &ctx.req, &ctx.db, &ctx.result)
            .await?;
    let mut rows = present_all(&cfg.common.presenter, &ctx.result, &ctx.req, ctx.conditions.fields.as_deref())?;
    attach_can(&mut rows, answers);
    let body = rows.iter().map(Record::to_json).collect::<Vec<_>>();
    Ok(Outcome {
        response: Response::json(StatusCode::OK, serde_json::Value::Array(body)),
        after_commit: cfg.common.commit_events.defer(&ctx),
        written: Vec::new(),
    })
}

/// The steps of `list_all` for this config, in order.
pub fn describe_list_all<S: Send + Sync + 'static>(cfg: &ListAll<S>, info: &EndpointInfo) -> Vec<Step> {
    let parse = cfg.query.describe();
    let parse = if parse.is_empty() { "no query features".to_string() } else { parse.join(" · ") };
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("query.parse", parse));
    steps.push(Step::new("query.base", base_detail(info, Deleted::Hidden, parents, &[], &cfg.common.scope)));
    steps.extend(slot_steps(&cfg.before_query));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    let apply = query::describe_apply(&cfg.query, true);
    steps.push(Step::new("query.all", format!("{apply} · no LIMIT")));
    steps.extend(include_steps(&cfg.query));
    steps.extend(slot_steps(&cfg.after_query));
    steps.extend(can_steps(&cfg.common.can));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}
