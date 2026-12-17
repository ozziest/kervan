//! The flow `update` (PUT) and `patch` (PATCH) share. They differ in one step only: what the
//! rules validate (the sent form, or the current row merged with it).

use axum::http::StatusCode;

use super::insert::{references_detail, validate_detail};
use super::nested;
use super::shared::{
    Deleted, Outcome, Step, base_detail, check_parents, fillable_detail, find, item_query, parents_steps, parse_id,
    pk_value, precondition_steps, present, scope_query, slot_steps, step, view_steps, with_etag,
};
use crate::context::{AfterUpdate, BeforeUpdate, EndpointInfo, FoundItem, ItemQuery, ResourceCtx};
use crate::endpoints::EndpointCommon;
use crate::error::Halt;
use crate::etag::WriteGuard;
use crate::form::{self, Form};
use crate::hooks::Slot;
use crate::http::Response;
use crate::policy::Action;
use crate::schema::{Column, Relation};

/// What the rules see.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RulesOn {
    /// `update`: the sent (fillable) fields.
    Form,
    /// `patch`: the current row with the sent fields on top.
    ItemAndForm,
}

/// Borrowed config of an update or patch endpoint.
pub(crate) struct ItemWrite<'a, S> {
    pub common: &'a EndpointCommon<S, AfterUpdate<S>>,
    pub form: &'a Form,
    pub references: &'a [Relation],
    pub touch: Option<Column>,
    pub before_query: &'a Slot<ItemQuery<S>>,
    pub after_query: &'a Slot<FoundItem<S>>,
    pub before_write: &'a Slot<BeforeUpdate<S>>,
    pub after_write: &'a Slot<AfterUpdate<S>>,
    pub nested: &'a [crate::endpoints::Nested<S>],
    pub nested_policies: &'a crate::policy::Policies,
    pub rules_on: RulesOn,
}

pub(crate) async fn run<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: ItemWrite<'_, S>) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;

    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("query.base");
    let id = parse_id(&ctx.req, &ctx.endpoint)?;
    let query = item_query(&ctx.endpoint, id, Deleted::Hidden, parent.as_ref(), &cfg.common.scope)?;

    let ctx = ItemQuery { req: ctx.req, db: ctx.db, state: ctx.state, endpoint: ctx.endpoint, query };
    let mut ctx = cfg.before_query.run(ctx).await?;
    // After the hooks, so none can take it away (a hook that replaced `ctx.query` still gets it).
    scope_query(&cfg.common.row_scopes, ctx.endpoint.table, &ctx.req, &ctx.db, &mut ctx.query).await?;

    step("query.find");
    let item = find(&ctx.db, &ctx.query).await?;
    let version = ctx.endpoint.version;
    // On the row as stored, before a hook can change `ctx.item`.
    let expected = match &version {
        Some(version) => {
            step("precondition.check");
            version.check_if_match(&ctx.req, table, &item)?
        }
        None => None,
    };
    let guard = WriteGuard::new(version.as_ref(), expected, true);
    let ctx = cfg.after_query.run(ctx.into_found(item)).await?;

    step("form.fillable");
    let nested_keys: Vec<&str> = cfg.nested.iter().map(|n| n.key_in_body()).collect();
    let mut form = form::pick_with(&ctx.req, cfg.form, &nested_keys)?;

    cfg.common
        .policies
        .authorize(table.name, &ctx.req, &ctx.db, Action::Update, Some(&ctx.item), &form)
        .await?;

    let mut errors = Vec::new();
    let run = nested::Run {
        req: &ctx.req,
        db: &ctx.db,
        state: &ctx.state,
        endpoint: ctx.endpoint,
        action: Action::Update,
        policies: cfg.nested_policies,
    };
    let mut entries = nested::parse(&run, cfg.nested, &mut form, &mut errors).await?;
    if !entries.is_empty() {
        nested::authorize(&entries, Action::Update, cfg.nested_policies, &ctx.req, &ctx.db).await?;
    }

    step("form.validate");
    let found = match cfg.rules_on {
        RulesOn::Form => form::field_errors(table, cfg.form.rules(), &form, &form, &ctx.req),
        RulesOn::ItemAndForm => form::field_errors(table, cfg.form.rules(), &ctx.item.merged(&form), &form, &ctx.req),
    };
    errors.splice(0..0, found);
    nested::validate(&entries, &ctx.req, &mut errors);
    if errors.is_empty() && cfg.nested.iter().any(|n| n.link) {
        step("nested.check");
        nested::check(&mut entries, &cfg.common.row_scopes, &ctx.req, &ctx.db, &mut errors).await?;
    }
    if !errors.is_empty() {
        return Err(crate::error::ApiError::validation(errors).into());
    }

    if !cfg.references.is_empty() {
        step("form.references");
        form::check_references(&ctx.db, cfg.references, &form).await?;
    }

    if let Some(column) = cfg.touch {
        step("form.touch");
        form::stamp(&mut form, &[column]);
    }

    let mut before = ctx.into_before_update(form);
    before.nested_input = nested::lend(&mut entries);
    let mut ctx = cfg.before_write.run(before).await?;
    nested::take_back(&mut entries, std::mem::take(&mut ctx.nested_input));

    let mut written = Vec::new();
    let mut removed = Vec::new();
    let run = nested::Run {
        req: &ctx.req,
        db: &ctx.db,
        state: &ctx.state,
        endpoint: ctx.endpoint,
        action: Action::Update,
        policies: cfg.nested_policies,
    };
    let mut form = ctx.form.clone();
    nested::write_before(&run, &entries, &mut form, &mut written).await?;
    ctx.form = form;

    step("action.update");
    let pk = pk_value(table, &ctx.item)?;
    let updated = if ctx.form.is_empty() {
        Some(ctx.item.clone())
    } else {
        ctx.db.update_row(table, &pk, &ctx.form, &guard).await?
    };
    // No row back: it disappeared between the lookup and the UPDATE, or (If-Match) another
    // request changed its version in between.
    let updated = updated.ok_or_else(|| match guard.condition() {
        Some(_) => Halt::from(crate::etag::failed()),
        None => super::shared::not_found_on(table.name).into(),
    })?;

    let run = nested::Run {
        req: &ctx.req,
        db: &ctx.db,
        state: &ctx.state,
        endpoint: ctx.endpoint,
        action: Action::Update,
        policies: cfg.nested_policies,
    };
    nested::write_after(&run, &entries, &updated, &mut written, &mut removed).await?;

    let mut after = ctx.into_after(updated);
    after.nested = written;
    after.removed = removed;
    let ctx = cfg.after_write.run(after).await?;

    let mut body = present(&cfg.common.presenter, &ctx.item, &ctx.req, None)?;
    nested::present(cfg.nested, &ctx.nested, &ctx.req, &mut body)?;
    let written: Vec<_> = ctx
        .item
        .get_named(table.primary_key.name)
        .cloned()
        .into_iter()
        .collect();
    Ok(Outcome {
        response: with_etag(Response::json(StatusCode::OK, body), version.as_ref(), table, &ctx.item),
        after_commit: cfg.common.commit_events.defer(&ctx),
        written,
    })
}

pub(crate) fn describe<S: Send + Sync + 'static>(cfg: ItemWrite<'_, S>, info: &EndpointInfo) -> Vec<Step> {
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("query.base", base_detail(info, Deleted::Hidden, parents, &["pk = {id}"], &cfg.common.scope)));
    steps.extend(slot_steps(cfg.before_query));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    steps.push(Step::new("query.find", "LIMIT 1 → 404"));
    steps.extend(precondition_steps(info));
    steps.extend(slot_steps(cfg.after_query));
    steps.push(Step::new("form.fillable", fillable_detail(cfg.form)));
    steps.extend(cfg.common.policies.steps(info.table.name, Action::Update));
    steps.extend(nested::input_steps(cfg.nested));
    for n in cfg.nested.iter().filter(|n| n.creates()) {
        steps.extend(cfg.nested_policies.steps(n.view.table.name, Action::Create));
    }
    let validate = validate_detail(cfg.form.rules());
    steps.push(Step::new(
        "form.validate",
        match cfg.rules_on {
            RulesOn::Form => validate,
            RulesOn::ItemAndForm => format!("{validate} · rules see item + form"),
        },
    ));
    if cfg.nested.iter().any(|n| n.link) {
        steps.push(Step::new("nested.check", "keys to link are rows the client may see → 400"));
    }
    if !cfg.references.is_empty() {
        steps.push(Step::new("form.references", references_detail(cfg.references)));
    }
    if let Some(column) = cfg.touch {
        steps.push(Step::new("form.touch", column.name));
    }
    steps.extend(slot_steps(cfg.before_write));
    for n in cfg
        .nested
        .iter()
        .filter(|n| n.kind == crate::schema::RelationKind::HasOne)
    {
        steps.extend(nested::write_steps(n, Action::Update, cfg.nested_policies));
    }
    steps.push(Step::new(
        "action.update",
        match info.version {
            Some(v) if v.counts() => {
                format!("UPDATE .. SET {0} = {0} + 1 WHERE pk [AND {0} = If-Match] RETURNING *", v.column.name)
            }
            Some(v) => format!("UPDATE .. WHERE pk [AND {} = If-Match] RETURNING * → 412", v.column.name),
            None => "UPDATE .. WHERE pk RETURNING *".to_string(),
        },
    ));
    for n in cfg
        .nested
        .iter()
        .filter(|n| n.kind != crate::schema::RelationKind::HasOne)
    {
        steps.extend(nested::write_steps(n, Action::Update, cfg.nested_policies));
    }
    steps.extend(slot_steps(cfg.after_write));
    steps.extend(view_steps(&cfg.common.presenter));
    steps
}
