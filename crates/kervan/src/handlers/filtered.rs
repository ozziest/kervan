//! `patch_where` and `delete_where`: the rows come from `?q=` instead of a list of ids. After
//! the rows are found, the flow is the one of `bulk_patch` / `bulk_delete`.

use serde_json::Value;

use super::bulk::{limit_detail, malformed};
use super::bulk_delete::{delete_rows, describe_bulk_delete};
use super::bulk_patch::{describe_bulk_patch, patch_rows};
use super::shared::{Deleted, Outcome, Step, base_detail, base_query, check_parents, scope_query, step};
use crate::context::{EndpointInfo, ResourceCtx};
use crate::endpoints::{BulkDelete, BulkLimit, BulkPatch, EndpointCommon, WhereRules};
use crate::error::{ApiError, Halt};
use crate::query::{self, Filter};
use crate::record::Record;

/// `PATCH /{path}?q=..` `{..}`, always in one transaction.
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `query.parse`     q, only the opened filters → 400; [.require_filter] no q → 400 `filter.required`
/// 2. `query.base`      [parent] [AND where_eq] [AND deleted_at IS NULL]
///    `> scope`         [Api::scope]
/// 3. `query.find`      + (q), at most max_items + 1 rows → more than max_items: 400 `bulk.too_many`
///
///    Then the steps of `bulk_patch` from `form.fillable` on, with the body as `set`.
pub async fn patch_where<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &BulkPatch<S>) -> Result<Outcome, Halt> {
    let set = match ctx.req.body() {
        Value::Object(set) => Value::Object(set.clone()),
        _ => return Err(malformed(r#"{"column": value, ..}"#)),
    };
    let rows = find_matching(&ctx, &cfg.common, &cfg.select, &cfg.limit).await?;
    patch_rows(ctx, cfg, rows, set).await
}

/// `DELETE /{path}?q=..`, always in one transaction.
///
/// Steps 0 to 3 of `patch_where`, then the steps of `bulk_delete` from the policy on.
pub async fn delete_where<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &BulkDelete<S>) -> Result<Outcome, Halt> {
    let rows = find_matching(&ctx, &cfg.common, &cfg.select, &cfg.limit).await?;
    delete_rows(ctx, cfg, rows).await
}

/// Steps 0 to 3: every row the request's filter matches, inside the endpoint's limits.
async fn find_matching<S: Send + Sync + 'static, F>(
    ctx: &ResourceCtx<S>,
    common: &EndpointCommon<S, F>,
    select: &WhereRules,
    limit: &BulkLimit,
) -> Result<Vec<Record>, Halt> {
    let table = ctx.endpoint.table;
    let parent = check_parents(&ctx.db, &ctx.req, &common.parents, &common.row_scopes).await?;

    step("query.parse");
    let conditions = query::parse(&ctx.req, &select.query, table, false)?;
    let empty = match &conditions.filter {
        None => true,
        Some(Filter::Group(_, items)) => items.is_empty(),
        Some(Filter::Cond(_)) => false,
    };
    if select.require_filter && empty {
        return Err(ApiError::bad_request("filter.required", "This endpoint needs a filter in `q`.").into());
    }

    step("query.base");
    let mut query = base_query(&ctx.endpoint, Deleted::Hidden, parent.as_ref(), &common.scope)?;
    scope_query(&common.row_scopes, table, &ctx.req, &ctx.db, &mut query).await?;

    step("query.find");
    let related = query::related_rows(&conditions, &select.query, &common.row_scopes, &ctx.req, &ctx.db).await?;
    query::apply(&mut query, &conditions, ctx.db.backend(), &related)?;
    if let Some(max) = limit.max() {
        query.limit(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1));
    }
    let rows = ctx.db.all(&query).await?;
    if let Some(max) = limit.max()
        && rows.len() > max
    {
        return Err(ApiError::bad_request(
            "bulk.too_many",
            format!("The filter matches more than {max} rows; nothing was written."),
        )
        .param("max", max)
        .into());
    }
    Ok(rows)
}

/// The steps of `patch_where` for this config.
pub fn describe_patch_where<S: Send + Sync + 'static>(cfg: &BulkPatch<S>, info: &EndpointInfo) -> Vec<Step> {
    let mut steps = find_steps(info, &cfg.common, &cfg.select, &cfg.limit);
    steps.extend(
        describe_bulk_patch(cfg, info)
            .into_iter()
            .skip_while(|s| s.label != "form.fillable"),
    );
    steps
}

/// The steps of `delete_where` for this config.
pub fn describe_delete_where<S: Send + Sync + 'static>(cfg: &BulkDelete<S>, info: &EndpointInfo) -> Vec<Step> {
    let mut steps = find_steps(info, &cfg.common, &cfg.select, &cfg.limit);
    steps.extend(
        describe_bulk_delete(cfg, info)
            .into_iter()
            .skip_while(|s| s.label != "query.find")
            .skip(1),
    );
    steps
}

fn find_steps<S, F>(
    info: &EndpointInfo,
    common: &EndpointCommon<S, F>,
    select: &WhereRules,
    limit: &BulkLimit,
) -> Vec<Step> {
    let mut steps = super::shared::parents_steps(&common.parents, &common.row_scopes);
    let mut parse = select.query.describe();
    if select.require_filter {
        parse.push("q required".to_string());
    }
    steps.push(Step::new("query.parse", parse.join(" · ")));
    steps.push(Step::new("query.base", base_detail(info, Deleted::Hidden, &common.parents, &[], &common.scope)));
    steps.extend(common.row_scopes.steps(info.table.name));
    steps.push(Step::new("query.find", format!("(q) · {}", limit_detail("rows", limit))));
    steps
}
