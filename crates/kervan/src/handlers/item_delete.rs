//! The flow `delete` and `force_delete` share. They differ in two steps: whether soft-deleted
//! rows are found, and whether the action is a soft delete.

use super::shared::{
    Deleted, Outcome, Step, base_detail, check_parents, find, item_query, parents_steps, parse_id, pk_value,
    precondition_steps, scope_query, slot_steps, step,
};
use crate::context::{AfterDelete, BeforeDelete, EndpointInfo, FoundItem, ItemQuery, ResourceCtx};
use crate::endpoints::EndpointCommon;
use crate::error::Halt;
use crate::etag::WriteGuard;
use crate::hooks::Slot;
use crate::http::Response;
use crate::policy::Action;
use crate::query::write;
use crate::value::{format_timestamp, now};

/// Borrowed config of a delete or force_delete endpoint.
pub(crate) struct ItemDelete<'a, S> {
    pub common: &'a EndpointCommon<S, AfterDelete<S>>,
    pub before_query: &'a Slot<ItemQuery<S>>,
    pub after_query: &'a Slot<FoundItem<S>>,
    pub before_delete: &'a Slot<BeforeDelete<S>>,
    pub after_delete: &'a Slot<AfterDelete<S>>,
    /// `true` for force_delete: finds soft-deleted rows and always runs a real DELETE.
    pub force: bool,
}

impl<S> ItemDelete<'_, S> {
    fn deleted(&self) -> Deleted {
        if self.force { Deleted::Included } else { Deleted::Hidden }
    }
}

pub(crate) async fn run<S: Send + Sync + 'static>(
    ctx: ResourceCtx<S>,
    cfg: ItemDelete<'_, S>,
) -> Result<Outcome, Halt> {
    let table = ctx.endpoint.table;

    let parent = check_parents(&ctx.db, &ctx.req, &cfg.common.parents, &cfg.common.row_scopes).await?;

    step("query.base");
    let id = parse_id(&ctx.req, &ctx.endpoint)?;
    let query = item_query(&ctx.endpoint, id, cfg.deleted(), parent.as_ref(), &cfg.common.scope)?;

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
    let guard = WriteGuard::new(version.as_ref(), expected, false);
    let ctx = cfg.after_query.run(ctx.into_found(item)).await?;

    cfg.common
        .policies
        .authorize(table.name, &ctx.req, &ctx.db, Action::Delete, Some(&ctx.item), &crate::record::Record::new())
        .await?;

    let ctx = cfg.before_delete.run(ctx.into_before_delete()).await?;

    step("action.delete");
    let pk = pk_value(table, &ctx.item)?;
    let written: Vec<_> = ctx
        .item
        .get_named(table.primary_key.name)
        .cloned()
        .into_iter()
        .collect();
    let ctx = match (ctx.endpoint.soft_delete, cfg.force) {
        (Some(column), false) => {
            let row = ctx
                .db
                .soft_delete_row(table, &pk, column, &format_timestamp(&now()), &guard)
                .await?;
            // No row back: another request soft-deleted it between the lookup and the UPDATE,
            // or (If-Match) changed its version.
            let row = row.ok_or_else(|| gone(&guard, table.name))?;
            ctx.into_after_with(row)
        }
        _ => {
            let deleted = ctx.db.execute(&write::delete(table, &pk, &guard)).await?;
            if deleted == 0 && guard.condition().is_some() {
                return Err(crate::etag::failed().into());
            }
            ctx.into_after()
        }
    };

    let ctx = cfg.after_delete.run(ctx).await?;

    Ok(Outcome { response: Response::no_content(), after_commit: cfg.common.commit_events.defer(&ctx), written })
}

/// The row was not there for the write: `412` when the write had an `If-Match` guard, else `404`.
fn gone(guard: &WriteGuard, table: &str) -> Halt {
    match guard.condition() {
        Some(_) => crate::etag::failed().into(),
        None => super::shared::not_found_on(table).into(),
    }
}

pub(crate) fn describe<S: Send + Sync + 'static>(cfg: ItemDelete<'_, S>, info: &EndpointInfo) -> Vec<Step> {
    let parents = &cfg.common.parents;
    let mut steps = parents_steps(parents, &cfg.common.row_scopes);
    steps.push(Step::new("query.base", base_detail(info, cfg.deleted(), parents, &["pk = {id}"], &cfg.common.scope)));
    steps.extend(slot_steps(cfg.before_query));
    steps.extend(cfg.common.row_scopes.steps(info.table.name));
    steps.push(Step::new("query.find", "LIMIT 1 → 404"));
    steps.extend(precondition_steps(info));
    steps.extend(slot_steps(cfg.after_query));
    steps.extend(cfg.common.policies.steps(info.table.name, Action::Delete));
    steps.extend(slot_steps(cfg.before_delete));
    let action = match (info.soft_delete, cfg.force) {
        (Some(column), false) => format!("UPDATE SET {} = now() WHERE pk (soft delete)", column.name),
        _ => "DELETE .. WHERE pk".to_string(),
    };
    steps.push(Step::new("action.delete", action));
    steps.extend(slot_steps(cfg.after_delete));
    steps
}
