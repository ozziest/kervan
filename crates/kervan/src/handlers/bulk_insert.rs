use axum::http::StatusCode;
use serde_json::{Value, json};

use super::bulk::{ItemErrors, limit_detail, read_items};
use super::insert::{references_detail, validate_detail};
use super::shared::{
    Outcome, Step, check_parents, fillable_detail, parents_steps, present, slot_steps, step, view_steps,
};
use crate::context::{BeforeInsert, EndpointInfo, ResourceCtx};
use crate::endpoints::BulkInsert;
use crate::error::Halt;
use crate::form;
use crate::http::{Request, Response};
use crate::parents::ParentLink;
use crate::policy::{Action, with_param};
use crate::record::Record;

/// `POST /{path}/bulk` `{"items": [{..}, ..]}`, always in one transaction.
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `bulk.items`      the list → 400 `bulk.malformed`, `bulk.empty`, `bulk.too_many`
///
///    For every item, before anything is written (each item is the request body its steps see):
/// 2. `form.fillable`   item → form, only fillable keys
/// 3. `form.validate`   rules + column types
///    `form.bind_parent` [Resource::under] form[link] = URL value (+ the relation's fixed columns)
/// 4. `form.references` [.must_exist]
/// 5. `form.timestamps` [.timestamps]
///    → any item failed: 400 `validation` with `items: { "<index>": { field: [..] } }`, nothing written
///
///    Then for every item, in order:
/// 6. ▸ before_insert   ctx: BeforeInsert
/// 7. `action.insert`   INSERT .. RETURNING all columns → item
/// 8. ▸ after_insert    ctx: AfterInsert
///    `view`            [.view | Resource::view | Api::map_records]
/// 9. respond 201 `{ "data": [..] }`; after_commit events run once per item
pub async fn bulk_insert<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &BulkInsert<S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;

    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;
    let items = read_items(&ctx.req, &cfg.limit)?;

    // Every item is checked before the first write: one bad item writes nothing.
    let mut errors = ItemErrors::default();
    let mut ready: Vec<(Request, Record)> = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let req = ctx.req.clone().with_body(item);
        let checked = check_item(&ctx, cfg, &req, parent.as_ref(), index).await;
        if let Some(form) = errors.keep(index.to_string(), checked)? {
            ready.push((req, form));
        }
    }
    errors.check()?;

    let mut finals = Vec::with_capacity(ready.len());
    for (req, form) in ready {
        let before = BeforeInsert {
            req,
            db: ctx.db.clone(),
            state: ctx.state.clone(),
            endpoint: ctx.endpoint,
            form,
            nested_input: Vec::new(),
        };
        let before = cfg.before_insert.run(before).await?;
        step("action.insert");
        let item = before.db.insert_row(table, &before.form).await?;
        finals.push(
            cfg.after_insert
                .run(before.into_after(item, Vec::new()))
                .await?,
        );
    }

    let mut data = Vec::with_capacity(finals.len());
    let mut written = Vec::with_capacity(finals.len());
    for done in &finals {
        data.push(present(&cfg.common.presenter, &done.item, &done.req, None)?);
        written.extend(done.item.get_named(table.primary_key.name).cloned());
    }
    Ok(Outcome {
        response: Response::json(StatusCode::CREATED, json!({ "data": Value::Array(data) })),
        after_commit: cfg.common.commit_events.defer_all(&finals),
        written,
    })
}

/// Steps 2 to 5 of one item: its form, ready to insert, or why it cannot be.
async fn check_item<S: Send + Sync + 'static>(
    ctx: &ResourceCtx<S>,
    cfg: &BulkInsert<S>,
    req: &Request,
    parent: Option<&ParentLink>,
    index: usize,
) -> Result<Record, Halt> {
    step("form.fillable");
    let mut form = form::pick(req, &cfg.form)?;

    cfg.common
        .policies
        .authorize(ctx.endpoint.table.name, req, &ctx.db, Action::Create, None, &form)
        .await
        .map_err(|halt| with_param(halt, "item", index))?;

    step("form.validate");
    form::validate(ctx.endpoint.table, cfg.form.rules(), &form, req)?;

    if let Some(link) = parent {
        step("form.bind_parent");
        for (column, value) in link.equalities() {
            form.set(column, value);
        }
    }

    if !cfg.references.is_empty() {
        step("form.references");
        form::check_references(&ctx.db, &cfg.references, &form).await?;
    }

    if let Some((created, updated)) = cfg.timestamps {
        step("form.timestamps");
        form::stamp(&mut form, &[created, updated]);
    }
    Ok(form)
}

/// The steps of `bulk_insert` for this config, for one item (each item repeats them).
pub fn describe_bulk_insert<S: Send + Sync + 'static>(cfg: &BulkInsert<S>, info: &EndpointInfo) -> Vec<Step> {
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("bulk.items", limit_detail("items", &cfg.limit)));
    steps.push(Step::new("form.fillable", fillable_detail(&cfg.form)));
    steps.extend(cfg.common.policies.steps(info.table.name, Action::Create));
    steps.push(Step::new(
        "form.validate",
        format!("{} · every item before any write", validate_detail(cfg.form.rules())),
    ));
    if let Some(parent) = parents.last()
        && let (Some(link), Some(param)) = (parent.link, parent.param)
    {
        let mut detail = format!("{} = {{{param}}}", link.qualified());
        for eq in parent.link_fixed() {
            detail.push_str(&format!(", {}", eq.describe()));
        }
        steps.push(Step::new("form.bind_parent", detail));
    }
    if !cfg.references.is_empty() {
        steps.push(Step::new("form.references", references_detail(&cfg.references)));
    }
    if let Some((created, updated)) = cfg.timestamps {
        steps.push(Step::new("form.timestamps", format!("{}, {}", created.name, updated.name)));
    }
    steps.extend(slot_steps(&cfg.before_insert));
    steps.push(Step::new("action.insert", "INSERT .. RETURNING * (one per item)"));
    steps.extend(slot_steps(&cfg.after_insert));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}
