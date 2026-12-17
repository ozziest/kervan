use axum::http::StatusCode;
use serde_json::json;

use super::bulk::{DELETE_SHAPE, find_rows, find_steps, read_ids};
use super::shared::{Deleted, Outcome, Step, check_parents, not_found_on, parents_steps, pk_value, slot_steps, step};
use crate::context::{BeforeDelete, EndpointInfo, ResourceCtx};
use crate::endpoints::BulkDelete;
use crate::error::Halt;
use crate::etag::WriteGuard;
use crate::http::Response;
use crate::policy::{Action, with_param};
use crate::query::write;
use crate::value::{format_timestamp, now};

/// `DELETE /{path}/bulk` `{"ids": [..]}`, always in one transaction. `bulk_force_delete`
/// (`DELETE /{path}/bulk/force`) runs the same flow, but finds soft-deleted rows too and always
/// runs a real DELETE.
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `bulk.ids`        the ids → 400 `bulk.malformed`, `bulk.empty`, `bulk.too_many`, `bulk.id_unacceptable`
/// 2. `query.base`      WHERE pk IN {ids} [AND parent] [AND where_eq] [AND deleted_at IS NULL, not on force]
///    `> scope`         [Api::scope]
/// 3. `query.find`      every id must be found → 404 `item.not_found` with `params.missing`
///
///    ▸ authorize       [Api::policy] delete rules, every row before any write → 403 with `params.id`
///
///    Then for every row, in the order of `ids`:
/// 4. ▸ before_delete   ctx: BeforeDelete
/// 5. `action.delete`   soft delete (not force): UPDATE SET deleted_at = now() .. RETURNING *; otherwise DELETE .. WHERE pk
/// 6. ▸ after_delete    ctx: AfterDelete
/// 7. respond 200 `{ "deleted": n }`; after_commit events run once per row
pub async fn bulk_delete<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &BulkDelete<S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;

    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;
    let ids = read_ids(&ctx.req, table.primary_key, &cfg.limit, DELETE_SHAPE)?;
    let rows = find_rows(
        &ctx.db,
        &ctx.req,
        &ctx.endpoint,
        &ids,
        deleted(cfg),
        parent.as_ref(),
        &cfg.common.scope,
        &cfg.common.row_scopes,
    )
    .await?;
    delete_rows(ctx, cfg, rows).await
}

/// Policy, hooks and the DELETE for every row of `rows` (found by ids or by a filter), then the
/// `{"deleted": n}` answer. Shared by `bulk_delete` and `delete_where`.
pub(crate) async fn delete_rows<S: Send + Sync + 'static>(
    ctx: ResourceCtx<S>,
    cfg: &BulkDelete<S>,
    rows: Vec<crate::record::Record>,
) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;
    // The policy first, for every row: one refused row deletes nothing.
    for row in &rows {
        cfg.common
            .policies
            .authorize(table.name, &ctx.req, &ctx.db, Action::Delete, Some(row), &crate::record::Record::new())
            .await
            .map_err(|halt| with_param(halt, "id", pk_json(table, row)))?;
    }

    let guard = WriteGuard::new(ctx.endpoint.version.as_ref(), None, false);
    let mut finals = Vec::with_capacity(rows.len());
    let mut written = Vec::with_capacity(rows.len());
    for row in rows {
        let before = BeforeDelete {
            req: ctx.req.clone(),
            db: ctx.db.clone(),
            state: ctx.state.clone(),
            endpoint: ctx.endpoint,
            item: row,
        };
        let before = cfg.before_delete.run(before).await?;
        step("action.delete");
        let pk = pk_value(table, &before.item)?;
        written.extend(before.item.get_named(table.primary_key.name).cloned());
        let soft = if cfg.force { None } else { ctx.endpoint.soft_delete };
        let after = match soft {
            Some(column) => {
                let row = before
                    .db
                    .soft_delete_row(table, &pk, column, &format_timestamp(&now()), &guard)
                    .await?;
                // Gone, or soft-deleted by another request, between the lookup and the UPDATE.
                let row = row.ok_or_else(|| Halt::from(not_found_on(table.name)))?;
                before.into_after_with(row)
            }
            None => {
                if before
                    .db
                    .execute(&write::delete(table, &pk, &guard))
                    .await?
                    == 0
                {
                    return Err(not_found_on(table.name).into());
                }
                before.into_after()
            }
        };
        finals.push(cfg.after_delete.run(after).await?);
    }

    Ok(Outcome {
        response: Response::json(StatusCode::OK, json!({ "deleted": finals.len() })),
        after_commit: cfg.common.commit_events.defer_all(&finals),
        written,
    })
}

/// The steps of `bulk_delete` for this config, for one row (each row repeats the per-row steps).
pub fn describe_bulk_delete<S: Send + Sync + 'static>(cfg: &BulkDelete<S>, info: &EndpointInfo) -> Vec<Step> {
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.extend(find_steps(info, &cfg.limit, deleted(cfg), parents, &cfg.common.scope, &cfg.common.row_scopes));
    steps.extend(cfg.common.policies.steps(info.table.name, Action::Delete));
    steps.extend(slot_steps(&cfg.before_delete));
    let soft = if cfg.force { None } else { info.soft_delete };
    let action = match soft {
        Some(column) => format!("UPDATE SET {} = now() WHERE pk (soft delete, one per row)", column.name),
        None => "DELETE .. WHERE pk (one per row)".to_string(),
    };
    steps.push(Step::new("action.delete", action));
    steps.extend(slot_steps(&cfg.after_delete));
    steps
}

/// The primary key of `row`, for `params.id` of a refusal.
fn pk_json(table: &crate::schema::Table, row: &crate::record::Record) -> serde_json::Value {
    row.get_named(table.primary_key.name)
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

/// bulk_force_delete also finds soft-deleted rows.
fn deleted<S>(cfg: &BulkDelete<S>) -> Deleted {
    if cfg.force { Deleted::Included } else { Deleted::Hidden }
}
