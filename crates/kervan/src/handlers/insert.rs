use axum::http::StatusCode;

use super::shared::{
    Outcome, Step, check_parents, fillable_detail, parents_steps, present, slot_steps, step, view_steps,
};
use crate::context::{BeforeInsert, EndpointInfo, ResourceCtx};
use crate::endpoints::Insert;
use crate::error::{ApiError, Halt};
use crate::form;
use crate::http::Response;
use crate::policy::Action;

/// `POST /{path}`
///
/// 0. `parents.check`   [Resource::under] → 404
/// 1. `form.fillable`   body → form, only fillable keys
///    `nested.<name>.input` [.nested .input(hook)] body value → T → ▸ hook: rows or keys
///    ▸ authorize       [Api::policy] create rules, then the rules of the columns sent → 403
///    ▸ authorize       [.nested] each related row to create: its own table's create rules → 403
/// 2. `form.validate`   rules + column types, of the row and of each related row → 400 `{ errors }`
///    `nested.check`    [.nested] each key to link is a row the client may see → 400
///    `form.bind_parent` [Resource::under] form[link] = URL value (+ the relation's fixed columns)
/// 3. `form.references` [.must_exist] → 400 `{ errors }`
/// 4. `form.timestamps` [.timestamps]
///    `form.key`        [.key] the primary key is generated
/// 5. ▸ before_insert   ctx: BeforeInsert
///    `nested.<name>`   [.nested has_one] INSERT the related row (or take the linked one),
///    its key goes into the foreign key. Per written row: fixed columns, timestamps, .key,
///    .position, ▸ before_each (NestedRow); then ▸ before_write, INSERT, ▸ after_write (NestedRows)
/// 6. `action.insert`   INSERT .. RETURNING all columns → item
///    `nested.<name>`   [.nested has_many / through] INSERT the related rows / pivot rows
/// 7. ▸ after_insert    ctx: AfterInsert
///    `view`            [.view | Resource::view | Api::map_records]
/// 8. respond 201 with the item; after_commit events are handed to the wrapper
pub async fn insert<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &Insert<S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;

    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("form.fillable");
    let nested_keys: Vec<&str> = cfg.nested.iter().map(|n| n.key_in_body()).collect();
    let mut form = form::pick_with(&ctx.req, &cfg.form, &nested_keys)?;

    cfg.common
        .policies
        .authorize(table.name, &ctx.req, &ctx.db, Action::Create, None, &form)
        .await?;

    let mut errors = Vec::new();
    let run = super::nested::Run {
        req: &ctx.req,
        db: &ctx.db,
        state: &ctx.state,
        endpoint: ctx.endpoint,
        action: Action::Create,
        policies: &cfg.nested_policies,
    };
    let mut entries = super::nested::parse(&run, &cfg.nested, &mut form, &mut errors).await?;
    if !entries.is_empty() {
        super::nested::authorize(&entries, Action::Create, &cfg.nested_policies, &ctx.req, &ctx.db).await?;
    }

    step("form.validate");
    errors.splice(0..0, form::field_errors(table, cfg.form.rules(), &form, &form, &ctx.req));
    super::nested::validate(&entries, &ctx.req, &mut errors);
    if errors.is_empty() && cfg.nested.iter().any(|n| n.link) {
        step("nested.check");
        super::nested::check(&mut entries, &cfg.common.row_scopes, &ctx.req, &ctx.db, &mut errors).await?;
    }
    if !errors.is_empty() {
        return Err(ApiError::validation(errors).into());
    }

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

    if let Some(key) = cfg.key {
        step("form.key");
        form.set(table.primary_key, key.generate());
    }

    let nested_input = super::nested::lend(&mut entries);
    let ctx = BeforeInsert { req: ctx.req, db: ctx.db, state: ctx.state, endpoint: ctx.endpoint, form, nested_input };
    let mut ctx = cfg.before_insert.run(ctx).await?;
    super::nested::take_back(&mut entries, std::mem::take(&mut ctx.nested_input));

    let mut written = Vec::new();
    let run = super::nested::Run {
        req: &ctx.req,
        db: &ctx.db,
        state: &ctx.state,
        endpoint: ctx.endpoint,
        action: Action::Create,
        policies: &cfg.nested_policies,
    };
    let mut form = ctx.form.clone();
    super::nested::write_before(&run, &entries, &mut form, &mut written).await?;
    ctx.form = form;

    step("action.insert");
    let item = ctx.db.insert_row(table, &ctx.form).await?;

    let run = super::nested::Run {
        req: &ctx.req,
        db: &ctx.db,
        state: &ctx.state,
        endpoint: ctx.endpoint,
        action: Action::Create,
        policies: &cfg.nested_policies,
    };
    super::nested::write_after(&run, &entries, &item, &mut written, &mut Vec::new()).await?;

    let ctx = cfg.after_insert.run(ctx.into_after(item, written)).await?;

    let mut body = present(&cfg.common.presenter, &ctx.item, &ctx.req, None)?;
    super::nested::present(&cfg.nested, &ctx.nested, &ctx.req, &mut body)?;
    Ok(Outcome {
        response: super::shared::with_etag(
            Response::json(StatusCode::CREATED, body),
            ctx.endpoint.version.as_ref(),
            ctx.endpoint.table,
            &ctx.item,
        ),
        after_commit: cfg.common.commit_events.defer(&ctx),
        written: ctx
            .item
            .get_named(table.primary_key.name)
            .cloned()
            .into_iter()
            .collect(),
    })
}

/// The steps of `insert` for this config, in order.
pub fn describe_insert<S: Send + Sync + 'static>(cfg: &Insert<S>, info: &EndpointInfo) -> Vec<Step> {
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("form.fillable", fillable_detail(&cfg.form)));
    steps.extend(cfg.common.policies.steps(info.table.name, Action::Create));
    steps.extend(super::nested::input_steps(&cfg.nested));
    for nested in &cfg.nested {
        if nested.creates() {
            steps.extend(
                cfg.nested_policies
                    .steps(nested.view.table.name, Action::Create),
            );
        }
    }
    steps.push(Step::new("form.validate", validate_detail(cfg.form.rules())));
    if cfg.nested.iter().any(|n| n.link) {
        steps.push(Step::new("nested.check", "keys to link are rows the client may see → 400"));
    }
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
    if let Some(key) = cfg.key {
        steps.push(Step::new("form.key", format!("{} = {}", info.table.primary_key.name, key.describe())));
    }
    steps.extend(slot_steps(&cfg.before_insert));
    for nested in cfg
        .nested
        .iter()
        .filter(|n| n.kind == crate::schema::RelationKind::HasOne)
    {
        steps.extend(super::nested::write_steps(nested, Action::Create, &cfg.nested_policies));
    }
    steps.push(Step::new("action.insert", "INSERT .. RETURNING *"));
    for nested in cfg
        .nested
        .iter()
        .filter(|n| n.kind != crate::schema::RelationKind::HasOne)
    {
        steps.extend(super::nested::write_steps(nested, Action::Create, &cfg.nested_policies));
    }
    steps.extend(slot_steps(&cfg.after_insert));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}

pub(crate) fn references_detail(relations: &[crate::schema::Relation]) -> String {
    relations
        .iter()
        .map(|r| r.describe())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn validate_detail(rules: Option<&crate::rules::Rules>) -> String {
    match rules {
        Some(rules) if !rules.describe().is_empty() => format!("{} · column types", rules.describe().join(" · ")),
        _ => "column types".to_string(),
    }
}
