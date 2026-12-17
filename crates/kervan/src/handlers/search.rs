use axum::http::StatusCode;
use serde_json::{Map, Value};

use super::shared::{
    Deleted, Outcome, Step, attach_can, base_detail, base_query, can_answers, can_steps, check_parents, include_steps,
    load_includes, parents_steps, present_all, scope_query, slot_steps, step, view_steps,
};
use crate::context::{EndpointInfo, ListQuery, ResourceCtx};
use crate::endpoints::Search;
use crate::error::{ApiError, Halt};
use crate::http::{Request, Response};
use crate::query::{self, Page, PageRequest};
use crate::record::Record;
use crate::schema::Column;
use crate::search::{
    HIGHLIGHT_KEY, MAX_RESULT_WINDOW, MAX_TEXT, SearchError, SearchFilter, SearchHits, SearchQuery, SearchRuntime,
    highlight, sortable_on_engine, to_engine,
};
use crate::value::to_typed;

/// `GET /{path}/search?text=..`
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `query.parse`     text (required, ≤ 200 characters), page, per_page, q, sort, fields, with [if opened]
/// 2. `query.base`      FROM table [WHERE parent link AND deleted_at IS NULL AND where_eq]
/// 3. ▸ before_query    ctx: ListQuery (`ctx.query` is what the engine's ids are checked with)
/// 4. `search.engine`   text + parent link, `where_eq` values, `q` and sort → ids (in `sort` order,
///    then best first), total → 503 if down
/// 5. `query.fetch`     the base query AND pk IN (ids); ids the database does not confirm are dropped;
///    rows in the engine's order
///    `include.load`    [.include] one IN (..) query per relation in `?with=`
/// 6. ▸ after_query     ctx: PageResult
/// 7. `view`            [.view | Resource::view | Api::map_records | fields]
///    `search.highlight` [.highlight] `_highlight` from the values in the response
/// 8. respond 200 `{ data, pagination }` (`total` is the engine's count)
pub async fn search<S: Send + Sync + 'static>(
    ctx: ResourceCtx<S>,
    cfg: &Search<S>,
    engine: Option<&SearchRuntime>,
) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;
    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("query.parse");
    let text = text(&ctx.req)?;
    let page = PageRequest::parse(&ctx.req, cfg.per_page)?;
    let conditions = query::parse(&ctx.req, &cfg.query, table, true)?;

    step("query.base");
    let query = base_query(&ctx.endpoint, Deleted::Hidden, parent.as_ref(), &cfg.common.scope)?;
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
    let row_scope = scope_query(&cfg.common.row_scopes, ctx.endpoint.table, &ctx.req, &ctx.db, &mut ctx.query).await?;

    step("search.engine");
    let page = ctx
        .page
        .ok_or_else(|| Halt::internal("a before_query hook set ctx.page to None on search"))?;
    let offset = page.offset()?;
    if offset.saturating_add(page.per_page) > MAX_RESULT_WINDOW {
        return Err(ApiError::bad_request(
            "search.too_far",
            format!("Search results stop at {MAX_RESULT_WINDOW}. Use more specific words instead of a later page."),
        )
        .param("max", MAX_RESULT_WINDOW)
        .into());
    }
    // The same equalities the database query has, so paging and `total` match it.
    let mut equals = cfg.common.scope.clone();
    if let Some(link) = &parent {
        equals.push((link.column, link.value.clone()));
    }
    let engine = engine.ok_or_else(|| Halt::internal("a search endpoint runs without a search engine"))?;
    // The client's `?q=` as the hooks left it; the database applies it again in `query.fetch`.
    let filter = ctx.conditions.filter.as_ref().map(to_engine).transpose()?;
    // The row scope goes to the engine too, so paging and `total` count only rows the client may see.
    // `Scope::none()`: no row to find, the engine is not asked.
    let nothing = row_scope.as_ref().is_some_and(|s| s.is_none());
    let scoped = match &row_scope {
        Some(_) if nothing => None,
        Some(scope) => {
            scope
                .engine_filter(cfg.index.name, cfg.index.keys, &ctx.db)
                .await?
        }
        None => None,
    };
    let filter = match (filter, scoped) {
        (Some(client), Some(scope)) => Some(SearchFilter::All(vec![scope, client])),
        (client, scope) => scope.or(client),
    };
    let wanted = if cfg.highlight.is_empty() { Vec::new() } else { highlight::wanted(&text) };
    // `?sort=` as the hooks left it. A hook may only use columns the engine can sort on.
    for (column, _) in &ctx.conditions.sort {
        if !cfg.index.keys.contains(column) || !sortable_on_engine(*column) {
            return Err(Halt::internal(format!(
                "search: a hook sorts on `{}`, which index `{}` cannot sort on",
                column.name, cfg.index.name
            )));
        }
    }
    let sort = ctx.conditions.sort.clone();
    let request = SearchQuery { text, equals, filter, sort, from: offset, size: page.per_page };
    let hits = if nothing {
        SearchHits::default()
    } else {
        engine
            .engine()
            .search(&cfg.index, &request)
            .await
            .map_err(|e| unavailable(cfg.index.name, &e))?
    };

    step("query.fetch");
    let mut data = fetch(&ctx, &hits.ids).await?;
    if data.len() < hits.ids.len() {
        tracing::debug!(target: "kervan", index = cfg.index.name, found = hits.ids.len(), confirmed = data.len(),
            "search: ids the database does not confirm were dropped (a stale index? run `kervan search reindex`)");
    }
    load_includes(&ctx.db, &ctx.req, &cfg.query, &ctx.conditions.with, &mut data).await?;
    // The engine's hits, not the confirmed rows: a dropped id still took a place on this page.
    let seen = offset.saturating_add(u64::try_from(hits.ids.len()).unwrap_or(u64::MAX));
    let has_next = seen < hits.total;
    let result =
        Page { data, total: Some(hits.total), per_page: page.per_page, current_page: page.page, offset, has_next };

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
    if !cfg.highlight.is_empty() {
        step("search.highlight");
        for row in &mut data {
            add_highlight(row, &cfg.highlight, &wanted, cfg.index.exact);
        }
    }
    let page = Page { data, ..ctx.result.clone() };
    Ok(Outcome {
        response: Response::json(StatusCode::OK, page.to_json()),
        after_commit: cfg.common.commit_events.defer(&ctx),
        written: Vec::new(),
    })
}

/// `_highlight` on a returned row: the fields of `columns` the row shows as text, with a match.
fn add_highlight(row: &mut Record, columns: &[Column], wanted: &[String], exact: bool) {
    let mut out = Map::new();
    for column in columns {
        if let Some(text) = row.get_named(column.name).and_then(Value::as_str) {
            let fragments = highlight::fragments(text, wanted, exact);
            if !fragments.is_empty() {
                out.insert(column.name.to_string(), Value::Array(fragments));
            }
        }
    }
    row.set_extra(HIGHLIGHT_KEY, Value::Object(out));
}

/// `?text=`: required, not blank, at most `MAX_TEXT` characters.
fn text(req: &Request) -> Result<String, Halt> {
    let text = req.query_param("text").map(str::trim).unwrap_or("");
    if text.is_empty() {
        return Err(ApiError::bad_request("search.text_required", "The text parameter is required.").into());
    }
    if text.chars().count() > MAX_TEXT {
        return Err(ApiError::bad_request(
            "search.text_too_long",
            format!("The text parameter is too long (at most {MAX_TEXT} characters)."),
        )
        .param("max", MAX_TEXT)
        .into());
    }
    Ok(text.to_string())
}

/// The rows of `ids` the endpoint's query confirms, in the order of `ids`.
async fn fetch<S>(ctx: &ListQuery<S>, ids: &[Value]) -> Result<Vec<Record>, Halt> {
    let pk = ctx.endpoint.table.primary_key;
    // An id of the wrong type (an index of another table?) cannot match a row: skipped.
    let typed: Vec<_> = ids.iter().filter_map(|id| to_typed(pk, id).ok()).collect();
    if typed.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = ctx.query.clone();
    // A search endpoint has no related filters (KERVAN-E051).
    query::apply_filter(&mut query, &ctx.conditions, ctx.db.backend(), &query::RelatedRows::default());
    query.where_in(pk, typed)?;
    let mut rows = ctx.db.all(&query).await?;
    let rank = |row: &Record| {
        row.get(pk)
            .and_then(|value| ids.iter().position(|id| same_id(id, value)))
            .unwrap_or(usize::MAX)
    };
    rows.sort_by_key(rank);
    Ok(rows)
}

/// `7` and `7`, `"a"` and `"a"`; a number the engine returned as `7.0` still matches `7`.
fn same_id(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// 503 for the client, the reason in the log only.
fn unavailable(index: &str, error: &SearchError) -> Halt {
    match error {
        SearchError::Unavailable(_) => tracing::warn!(target: "kervan", index, %error, "search: engine call failed"),
        SearchError::Rejected(_) => tracing::error!(target: "kervan", index, %error, "search: engine call failed"),
    }
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "search.unavailable", "Search is not available right now.").into()
}

/// The steps of `search` for this config, in order.
pub fn describe_search<S: Send + Sync + 'static>(cfg: &Search<S>, info: &EndpointInfo) -> Vec<Step> {
    let p = cfg.per_page;
    let per_page = if p.min == p.max {
        format!("per_page fixed at {}", p.default)
    } else {
        format!("per_page {}..={} (default {})", p.min, p.max, p.default)
    };
    let mut parse = vec![format!("text (≤ {MAX_TEXT} chars), page, {per_page}")];
    parse.extend(cfg.query.describe());
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("query.parse", parse.join(" · ")));
    steps.push(Step::new("query.base", base_detail(info, Deleted::Hidden, parents, &[], &cfg.common.scope)));
    steps.extend(slot_steps(&cfg.before_query));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    let typos = if cfg.index.exact { "exact words" } else { "typo tolerant" };
    let q = if cfg.query.filters.is_some() { " + q" } else { "" };
    let weights: Vec<String> = cfg
        .index
        .weights
        .iter()
        .map(|(c, w)| format!("{}^{w}", c.name))
        .collect();
    let weights = if weights.is_empty() { String::new() } else { format!(", {}", weights.join(" ")) };
    let order = if cfg.query.sort_by.is_empty() && cfg.query.default_sort.is_empty() {
        "ids best first"
    } else {
        "ids in sort order, then best first"
    };
    steps.push(Step::new(
        "search.engine",
        format!("index {} ({typos}{weights}){q} · {order}, total · 503 if unavailable", cfg.index.name),
    ));
    let q = if cfg.query.filters.is_some() { " AND (q)" } else { "" };
    steps.push(Step::new(
        "query.fetch",
        format!("base query{q} AND pk IN (ids) · engine order · unconfirmed ids dropped"),
    ));
    steps.extend(include_steps(&cfg.query));
    steps.extend(slot_steps(&cfg.after_query));
    steps.extend(can_steps(&cfg.common.can));
    steps.extend(view_steps(&cfg.common.presenter));
    if !cfg.highlight.is_empty() {
        let names: Vec<&str> = cfg.highlight.iter().map(|c| c.name).collect();
        steps.push(Step::new(
            "search.highlight",
            format!("_highlight: {} · from the response's values · plain parts, no HTML", names.join(", ")),
        ));
    }
    steps
}
