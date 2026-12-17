use axum::http::StatusCode;

use super::shared::{
    Deleted, Outcome, Step, attach_can, base_detail, base_query, can_answers, can_steps, check_parents, include_steps,
    load_includes, parents_steps, present_all, scope_query, slot_steps, step, view_steps,
};
use crate::context::{EndpointInfo, ListQuery, ResourceCtx};
use crate::endpoints::CursorPaginate;
use crate::error::Halt;
use crate::http::Response;
use crate::query::cursor::{self, Side};
use crate::query::{self, CursorPage, CursorRequest, CursorStart};
use crate::record::Record;

/// `GET /{path}` (keyset pages)
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `query.parse`     per_page, after | before | last, fields, sort, q, trashed [if opened]; anything not opened → 400
/// 2. `query.base`      FROM table [WHERE parent link AND deleted_at IS NULL (unless trashed)]
/// 3. ▸ before_query    ctx: ListQuery (`ctx.conditions` can still change)
/// 4. `query.cursor`    + (q) + ORDER BY order, pk; the cursor checked (signature, order, types)
///    → WHERE (order columns) beyond the cursor; LIMIT per_page + 1 (backwards for before/last)
///    `include.load`    [.include] one IN (..) query per relation in `?with=`
/// 5. ▸ after_query     ctx: CursorResult
/// 6. `view`            [.view | Resource::view | Api::map_records | fields]
/// 7. respond 200 `{ data, pagination: { perPage, next, previous, hasNext, hasPrevious } }`
pub async fn cursor_paginate<S: Send + Sync + 'static>(
    ctx: ResourceCtx<S>,
    cfg: &CursorPaginate<S>,
) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;
    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("query.parse");
    let request = CursorRequest::parse(&ctx.req, cfg.per_page)?;
    let conditions = query::parse(&ctx.req, &cfg.query, table, true)?;

    step("query.base");
    let deleted = if conditions.trashed() { Deleted::Included } else { Deleted::Hidden };
    let query = base_query(&ctx.endpoint, deleted, parent.as_ref(), &cfg.common.scope)?;

    let ctx =
        ListQuery { req: ctx.req, db: ctx.db, state: ctx.state, endpoint: ctx.endpoint, query, page: None, conditions };
    let mut ctx = cfg.before_query.run(ctx).await?;
    // After the hooks, so none can take it away (a hook that replaced `ctx.query` still gets it).
    scope_query(&cfg.common.row_scopes, ctx.endpoint.table, &ctx.req, &ctx.db, &mut ctx.query).await?;

    step("query.cursor");
    let key = cfg
        .key
        .ok_or_else(|| Halt::internal("cursor_paginate has no cursor key (Api::cursor_secret)"))?;
    let mut query = ctx.query.clone();
    let related = query::related_rows(&ctx.conditions, &cfg.query, &cfg.common.row_scopes, &ctx.req, &ctx.db).await?;
    query::apply(&mut query, &ctx.conditions, ctx.db.backend(), &related)?;
    let order = query.order().to_vec();
    let per_page = request.per_page;
    let backwards = matches!(request.start, CursorStart::Before(_) | CursorStart::Last);
    match &request.start {
        CursorStart::After(raw) | CursorStart::Before(raw) => {
            let side = if backwards { Side::Before } else { Side::After };
            let values = cursor::decode(&key, &order, raw)?;
            let condition = cursor::condition(&order, &values, side)?;
            let word = if backwards { "before" } else { "after" };
            query.and_group(condition, format!("({}) {word} cursor", cursor::describe(&order)));
        }
        CursorStart::First | CursorStart::Last => {}
    }
    if backwards {
        query.reverse_order();
    }
    query.limit(per_page.saturating_add(1));
    let mut data: Vec<Record> = ctx.db.all(&query).await?;
    // One row more than the page: there is more in the direction we read.
    let more = u64::try_from(data.len()).unwrap_or(u64::MAX) > per_page;
    data.truncate(usize::try_from(per_page).unwrap_or(usize::MAX));
    if backwards {
        data.reverse();
    }
    let (has_next, has_previous) = match request.start {
        CursorStart::First => (more, false),
        // A cursor means its row (or rows next to it) exist on the other side.
        CursorStart::After(_) => (more, true),
        CursorStart::Before(_) => (true, more),
        CursorStart::Last => (false, more),
    };
    let next = data
        .last()
        .filter(|_| has_next)
        .map(|row| cursor::encode(&key, &order, row));
    let previous = data
        .first()
        .filter(|_| has_previous)
        .map(|row| cursor::encode(&key, &order, row));
    load_includes(&ctx.db, &ctx.req, &cfg.query, &ctx.conditions.with, &mut data).await?;
    let result = CursorPage { data, per_page, next, previous, has_next, has_previous };

    let ctx = cfg.after_query.run(ctx.into_cursor(result)).await?;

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
    let page = CursorPage { data, ..ctx.result.clone() };
    Ok(Outcome {
        response: Response::json(StatusCode::OK, page.to_json()),
        after_commit: cfg.common.commit_events.defer(&ctx),
        written: Vec::new(),
    })
}

/// The steps of `cursor_paginate` for this config, in order.
pub fn describe_cursor_paginate<S: Send + Sync + 'static>(cfg: &CursorPaginate<S>, info: &EndpointInfo) -> Vec<Step> {
    let p = cfg.per_page;
    let per_page = if p.min == p.max {
        format!("per_page fixed at {}", p.default)
    } else {
        format!("per_page {}..={} (default {})", p.min, p.max, p.default)
    };
    let mut parse = vec![format!("after | before | last, {per_page}")];
    parse.extend(cfg.query.describe());
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("query.parse", parse.join(" · ")));
    steps.push(Step::new("query.base", base_detail(info, Deleted::Hidden, parents, &[], &cfg.common.scope)));
    steps.extend(slot_steps(&cfg.before_query));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    let apply = query::describe_apply(&cfg.query, true);
    let mut index: Vec<&str> = cfg.query.default_sort.iter().map(|(c, _)| c.name).collect();
    index.push(info.table.primary_key.name);
    steps.push(Step::new(
        "query.cursor",
        format!(
            "{apply} · WHERE beyond the signed cursor · LIMIT per_page + 1 (no COUNT, no OFFSET) · index on ({})",
            index.join(", ")
        ),
    ));
    steps.extend(include_steps(&cfg.query));
    steps.extend(slot_steps(&cfg.after_query));
    steps.extend(can_steps(&cfg.common.can));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}
