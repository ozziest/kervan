use axum::http::StatusCode;

use super::shared::{
    Deleted, Outcome, Step, attach_can, base_detail, base_query, can_answers, can_steps, check_parents, include_steps,
    load_includes, parents_steps, present_all, scope_query, slot_steps, step, view_steps,
};
use crate::context::{EndpointInfo, ListQuery, ResourceCtx};
use crate::endpoints::Paginate;
use crate::error::Halt;
use crate::http::Response;
use crate::query::{self, Page, PageRequest};

/// `GET /{path}`
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `query.parse`     page, per_page [paginate(PerPage)], fields, sort, q, trashed [if opened]; anything not opened → 400
/// 2. `query.base`      FROM table [WHERE parent link AND deleted_at IS NULL (unless trashed)]
/// 3. ▸ before_query    ctx: ListQuery (`ctx.conditions` can still change)
/// 4. `query.paginate`  + (q) + ORDER BY sort, pk; COUNT(*) + LIMIT/OFFSET [.without_total(): LIMIT per_page + 1, no COUNT]
///    `include.load`    [.include] one IN (..) query per relation in `?with=`
/// 5. ▸ after_query     ctx: PageResult
/// 6. `view`            [.view | Resource::view | Api::map_records | fields]
/// 7. respond 200 `{ data, pagination }`
pub async fn paginate<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &Paginate<S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;
    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("query.parse");
    let page = PageRequest::parse(&ctx.req, cfg.per_page)?;
    let conditions = query::parse(&ctx.req, &cfg.query, table, true)?;

    step("query.base");
    let deleted = if conditions.trashed() { Deleted::Included } else { Deleted::Hidden };
    let query = base_query(&ctx.endpoint, deleted, parent.as_ref(), &cfg.common.scope)?;

    let ctx = ListQuery {
        req: ctx.req,
        db: ctx.db,
        state: ctx.state,
        endpoint: ctx.endpoint,
        query,
        page: Some(page),
        conditions,
    };
    let mut ctx = cfg.before_query.run(ctx).await?;
    // After the hooks, so none can take it away (a hook that replaced `ctx.query` still gets it).
    scope_query(&cfg.common.row_scopes, ctx.endpoint.table, &ctx.req, &ctx.db, &mut ctx.query).await?;

    step("query.paginate");
    let page = ctx
        .page
        .ok_or_else(|| Halt::internal("a before_query hook set ctx.page to None on paginate"))?;
    let mut query = ctx.query.clone();
    let related = query::related_rows(&ctx.conditions, &cfg.query, &cfg.common.row_scopes, &ctx.req, &ctx.db).await?;
    query::apply(&mut query, &ctx.conditions, ctx.db.backend(), &related)?;
    let offset = page.offset()?;
    let (mut data, total, has_next) = if cfg.count {
        let total = ctx.db.count(&query).await?;
        query.limit(page.per_page).offset(offset);
        let data = ctx.db.all(&query).await?;
        let seen = offset.saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
        (data, Some(total), seen < total)
    } else {
        // `.without_total()`: one row more than the page tells whether a next page exists.
        query.limit(page.per_page.saturating_add(1)).offset(offset);
        let mut data = ctx.db.all(&query).await?;
        let has_next = u64::try_from(data.len()).unwrap_or(u64::MAX) > page.per_page;
        data.truncate(usize::try_from(page.per_page).unwrap_or(usize::MAX));
        (data, None, has_next)
    };
    load_includes(&ctx.db, &ctx.req, &cfg.query, &ctx.conditions.with, &mut data).await?;
    let result = Page { data, total, per_page: page.per_page, current_page: page.page, offset, has_next };

    let ctx = cfg.after_query.run(ctx.into_result(result)).await?;

    let fields = ctx.conditions.fields.as_deref();
    let answers = can_answers(
        &cfg.common.policies,
        &cfg.common.can,
        ctx.endpoint.table.name,
        &ctx.req,
        &ctx.db,
        &ctx.result.data,
    )
    .await?;
    let mut data = present_all(&cfg.common.presenter, &ctx.result.data, &ctx.req, fields)?;
    attach_can(&mut data, answers);
    let page = Page { data, ..ctx.result.clone() };
    Ok(Outcome {
        response: Response::json(StatusCode::OK, page.to_json()),
        after_commit: cfg.common.commit_events.defer(&ctx),
        written: Vec::new(),
    })
}

/// The steps of `paginate` for this config, in order.
pub fn describe_paginate<S: Send + Sync + 'static>(cfg: &Paginate<S>, info: &EndpointInfo) -> Vec<Step> {
    let p = cfg.per_page;
    let per_page = if p.min == p.max {
        format!("per_page fixed at {}", p.default)
    } else {
        format!("per_page {}..={} (default {})", p.min, p.max, p.default)
    };
    let mut parse = vec![format!("page, {per_page}")];
    parse.extend(cfg.query.describe());
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("query.parse", parse.join(" · ")));
    steps.push(Step::new("query.base", base_detail(info, Deleted::Hidden, parents, &[], &cfg.common.scope)));
    steps.extend(slot_steps(&cfg.before_query));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    let apply = query::describe_apply(&cfg.query, true);
    steps.push(Step::new(
        "query.paginate",
        if cfg.count {
            format!("{apply} · COUNT(*) + LIMIT/OFFSET")
        } else {
            format!("{apply} · LIMIT per_page + 1/OFFSET (no COUNT)")
        },
    ));
    steps.extend(include_steps(&cfg.query));
    steps.extend(slot_steps(&cfg.after_query));
    steps.extend(can_steps(&cfg.common.can));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}
