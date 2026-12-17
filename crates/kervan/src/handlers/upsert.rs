use axum::http::StatusCode;

use super::insert::{references_detail, validate_detail};
use super::shared::{Outcome, Step, fillable_detail, present, slot_steps, step, view_steps};
use crate::context::{BeforeInsert, EndpointInfo, ResourceCtx};
use crate::endpoints::Upsert;
use crate::error::{ApiError, Halt};
use crate::form;
use crate::http::Response;
use crate::i18n::Message;

/// `PUT /{path}`
///
/// 1. `form.fillable`   body → form, only fillable keys
/// 2. `form.validate`   rules + column types → 400 `{ errors }`
/// 3. `form.conflict`   every `.conflict_on` column sent and not null → else 400 `{ errors }`
/// 4. `form.references` [.must_exist] → 400 `{ errors }`
/// 5. `form.timestamps` [.timestamps] both columns; an existing row keeps its created time
/// 6. ▸ before_upsert   ctx: BeforeInsert (`ctx.endpoint.kind` is `Upsert`)
/// 7. `query.exists`    is there a row with these conflict values? (decides 200 or 201)
/// 8. `action.upsert`   INSERT .. ON CONFLICT (..) DO UPDATE SET .. RETURNING all columns → item
/// 9. ▸ after_upsert    ctx: AfterInsert
///    `view`            [.view | Resource::view | Api::map_records]
/// 10. respond 201 (created) or 200 (updated)
///
/// The statement is atomic. Without `.transaction()`, a request racing on the same conflict
/// values can make step 7 stale: the row is still right, only the status may say 201 for an
/// update or 200 for an insert. With `.transaction()` both run in one transaction.
pub async fn upsert<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &Upsert<S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;

    step("form.fillable");
    let mut form = form::pick(&ctx.req, &cfg.form)?;

    step("form.validate");
    form::validate(table, cfg.form.rules(), &form, &ctx.req)?;

    step("form.conflict");
    let missing: Vec<_> = cfg
        .conflict
        .iter()
        .filter(|c| form.get(**c).is_none_or(|v| v.is_null()))
        .collect();
    if !missing.is_empty() {
        let errors = missing
            .into_iter()
            .map(|column| (column.name.to_string(), vec![Message::new("required").with("field", column.name)]))
            .collect();
        return Err(ApiError::validation(errors).into());
    }

    if !cfg.references.is_empty() {
        step("form.references");
        form::check_references(&ctx.db, &cfg.references, &form).await?;
    }

    if let Some((created, updated)) = cfg.timestamps {
        step("form.timestamps");
        form::stamp(&mut form, &[created, updated]);
    }

    let ctx = BeforeInsert {
        req: ctx.req,
        db: ctx.db,
        state: ctx.state,
        endpoint: ctx.endpoint,
        form,
        nested_input: Vec::new(),
    };
    let ctx = cfg.before_upsert.run(ctx).await?;

    // Both run in `upsert_row`: the lookup first, then the write.
    step("query.exists");
    step("action.upsert");
    let keep: Vec<_> = cfg
        .timestamps
        .map(|(created, _)| created)
        .into_iter()
        .collect();
    let (item, existed) = ctx
        .db
        .upsert_row(table, &ctx.form, &cfg.conflict, &keep)
        .await?;

    let ctx = cfg
        .after_upsert
        .run(ctx.into_after(item, Vec::new()))
        .await?;

    let body = present(&cfg.common.presenter, &ctx.item, &ctx.req, None)?;
    let status = if existed { StatusCode::OK } else { StatusCode::CREATED };
    let written: Vec<_> = ctx
        .item
        .get_named(table.primary_key.name)
        .cloned()
        .into_iter()
        .collect();
    Ok(Outcome {
        response: super::shared::with_etag(
            Response::json(status, body),
            ctx.endpoint.version.as_ref(),
            ctx.endpoint.table,
            &ctx.item,
        ),
        after_commit: cfg.common.commit_events.defer(&ctx),
        written,
    })
}

/// The steps of `upsert` for this config, in order.
pub fn describe_upsert<S: Send + Sync + 'static>(cfg: &Upsert<S>, _info: &EndpointInfo) -> Vec<Step> {
    let conflict = cfg
        .conflict
        .iter()
        .map(|c| c.name)
        .collect::<Vec<_>>()
        .join(", ");
    let mut steps = vec![
        Step::new("form.fillable", fillable_detail(&cfg.form)),
        Step::new("form.validate", validate_detail(cfg.form.rules())),
        Step::new("form.conflict", format!("{conflict}: required")),
    ];
    if !cfg.references.is_empty() {
        steps.push(Step::new("form.references", references_detail(&cfg.references)));
    }
    if let Some((created, updated)) = cfg.timestamps {
        steps.push(Step::new(
            "form.timestamps",
            format!("{}, {} ({} kept on update)", created.name, updated.name, created.name),
        ));
    }
    steps.extend(slot_steps(&cfg.before_upsert));
    steps.push(Step::new("query.exists", format!("WHERE {conflict} = .. → 200 or 201")));
    steps.push(Step::new("action.upsert", format!("INSERT .. ON CONFLICT ({conflict}) DO UPDATE .. RETURNING *")));
    steps.extend(slot_steps(&cfg.after_upsert));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}
