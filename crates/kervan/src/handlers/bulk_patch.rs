use axum::http::StatusCode;
use serde_json::{Value, json};

use super::bulk::{ItemErrors, PATCH_SHAPE, find_rows, find_steps, id_key, read_ids};
use super::insert::{references_detail, validate_detail};
use super::shared::{
    Deleted, Outcome, Step, check_parents, fillable_detail, not_found_on, parents_steps, pk_value, present, slot_steps,
    step, view_steps,
};
use crate::context::{AfterUpdate, BeforeUpdate, EndpointInfo, ResourceCtx};
use crate::endpoints::BulkPatch;
use crate::error::Halt;
use crate::etag::WriteGuard;
use crate::form;
use crate::http::Response;
use crate::policy::{Action, with_param};

/// `PATCH /{path}/bulk` `{"ids": [..], "set": {..}}`, always in one transaction.
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `bulk.ids`        the ids → 400 `bulk.malformed`, `bulk.empty`, `bulk.too_many`, `bulk.id_unacceptable`
/// 2. `query.base`      WHERE pk IN {ids} [AND parent] [AND where_eq] [AND deleted_at IS NULL]
///    `> scope`         [Api::scope]
/// 3. `query.find`      every id must be found → 404 `item.not_found` with `params.missing`
/// 4. `form.fillable`   `set` → form, only fillable keys
///    ▸ authorize       [Api::policy] update rules + rules of the columns in `set`, every row → 403 with `params.id`
///
///    For every row, before anything is written:
/// 5. `form.validate`   rules on {row + form}, column types on the form
///    → any row failed: 400 `validation` with `items: { "<id>": { field: [..] } }`, nothing written
/// 6. `form.references` [.must_exist]
/// 7. `form.touch`      [.touch]
///
///    Then for every row, in the order of `ids`:
/// 8. ▸ before_patch    ctx: BeforeUpdate (`item` = this row as stored, `form` = the fields of `set`)
/// 9. `action.update`   UPDATE .. WHERE pk RETURNING all columns (an integer version counts up)
/// 10. ▸ after_patch    ctx: AfterUpdate, then `view`
/// 11. respond 200 `{ "data": [..] }`; after_commit events run once per row
pub async fn bulk_patch<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &BulkPatch<S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;

    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;
    let ids = read_ids(&ctx.req, table.primary_key, &cfg.limit, PATCH_SHAPE)?;
    let set = match ctx.req.body().get("set") {
        Some(Value::Object(set)) => Value::Object(set.clone()),
        _ => return Err(super::bulk::malformed(PATCH_SHAPE)),
    };
    let rows = find_rows(
        &ctx.db,
        &ctx.req,
        &ctx.endpoint,
        &ids,
        Deleted::Hidden,
        parent.as_ref(),
        &cfg.common.scope,
        &cfg.common.row_scopes,
    )
    .await?;
    patch_rows(ctx, cfg, rows, set).await
}

/// `set` on every row of `rows` (found by ids or by a filter): fillable, policy, validation of
/// every row before any write, hooks, UPDATE, then the `{"data": [..]}` answer. Shared by
/// `bulk_patch` and `patch_where`.
pub(crate) async fn patch_rows<S: Send + Sync + 'static>(
    ctx: ResourceCtx<S>,
    cfg: &BulkPatch<S>,
    rows: Vec<crate::record::Record>,
    set: Value,
) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;
    let ids: Vec<Value> = rows
        .iter()
        .map(|row| {
            row.get_named(table.primary_key.name)
                .cloned()
                .unwrap_or(Value::Null)
        })
        .collect();
    // The hooks and the rules see `set` as the request body.
    let req = ctx.req.clone().with_body(set);
    step("form.fillable");
    let mut form = form::pick(&req, &cfg.form)?;

    // The policy first, for every row: a refused row stops the request before any validation.
    for (row, id) in rows.iter().zip(&ids) {
        cfg.common
            .policies
            .authorize(table.name, &req, &ctx.db, Action::Update, Some(row), &form)
            .await
            .map_err(|halt| with_param(halt, "id", id.clone()))?;
    }

    // Every row is checked before the first write: one failing row writes nothing.
    let mut errors = ItemErrors::default();
    for (row, id) in rows.iter().zip(&ids) {
        step("form.validate");
        let checked = form::validate_on(table, cfg.form.rules(), &row.merged(&form), &form, &req);
        errors.keep(id_key(id), checked)?;
    }
    errors.check()?;

    if !cfg.references.is_empty() {
        step("form.references");
        form::check_references(&ctx.db, &cfg.references, &form).await?;
    }
    if let Some(column) = cfg.touch {
        step("form.touch");
        form::stamp(&mut form, &[column]);
    }

    // No If-Match per row: the write is not conditional, but an integer version still counts up.
    let guard = WriteGuard::new(ctx.endpoint.version.as_ref(), None, true);
    let mut finals: Vec<AfterUpdate<S>> = Vec::with_capacity(rows.len());
    for row in rows {
        let before = BeforeUpdate {
            req: req.clone(),
            db: ctx.db.clone(),
            state: ctx.state.clone(),
            endpoint: ctx.endpoint,
            item: row,
            form: form.clone(),
            nested_input: Vec::new(),
        };
        let before = cfg.before_patch.run(before).await?;
        step("action.update");
        let pk = pk_value(table, &before.item)?;
        let updated = if before.form.is_empty() {
            Some(before.item.clone())
        } else {
            before
                .db
                .update_row(table, &pk, &before.form, &guard)
                .await?
        };
        // Gone between the lookup and the UPDATE.
        let updated = updated.ok_or_else(|| Halt::from(not_found_on(table.name)))?;
        finals.push(cfg.after_patch.run(before.into_after(updated)).await?);
    }

    let mut data = Vec::with_capacity(finals.len());
    let mut written = Vec::with_capacity(finals.len());
    for done in &finals {
        data.push(present(&cfg.common.presenter, &done.item, &done.req, None)?);
        written.extend(done.item.get_named(table.primary_key.name).cloned());
    }
    Ok(Outcome {
        response: Response::json(StatusCode::OK, json!({ "data": Value::Array(data) })),
        after_commit: cfg.common.commit_events.defer_all(&finals),
        written,
    })
}

/// The steps of `bulk_patch` for this config, for one row (each row repeats the per-row steps).
pub fn describe_bulk_patch<S: Send + Sync + 'static>(cfg: &BulkPatch<S>, info: &EndpointInfo) -> Vec<Step> {
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.extend(find_steps(info, &cfg.limit, Deleted::Hidden, parents, &cfg.common.scope, &cfg.common.row_scopes));
    steps.push(Step::new("form.fillable", format!("set: {}", fillable_detail(&cfg.form))));
    steps.extend(cfg.common.policies.steps(info.table.name, Action::Update));
    steps.push(Step::new(
        "form.validate",
        format!("{} · rules see row + set · every row before any write", validate_detail(cfg.form.rules())),
    ));
    if !cfg.references.is_empty() {
        steps.push(Step::new("form.references", references_detail(&cfg.references)));
    }
    if let Some(column) = cfg.touch {
        steps.push(Step::new("form.touch", column.name));
    }
    steps.extend(slot_steps(&cfg.before_patch));
    steps.push(Step::new(
        "action.update",
        match info.version {
            Some(v) if v.counts() => {
                format!("UPDATE .. SET {0} = {0} + 1 WHERE pk RETURNING * (one per row)", v.column.name)
            }
            _ => "UPDATE .. WHERE pk RETURNING * (one per row)".to_string(),
        },
    ));
    steps.extend(slot_steps(&cfg.after_patch));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}
