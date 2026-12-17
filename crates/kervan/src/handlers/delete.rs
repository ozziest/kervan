use super::item_delete::{self, ItemDelete};
use super::shared::{Outcome, Step};
use crate::context::{EndpointInfo, ResourceCtx};
use crate::endpoints::Delete;
use crate::error::Halt;

/// `DELETE /{path}/{id}`
///
/// 1. `query.base`     WHERE pk = {id} [AND deleted_at IS NULL]
/// 2. ▸ before_query   ctx: ItemQuery
/// 3. `query.find`     → 404
/// 4. ▸ after_query    ctx: FoundItem
/// 5. ▸ before_delete  ctx: BeforeDelete
/// 6. `action.delete`  soft delete: UPDATE SET deleted_at = now() .. RETURNING *; otherwise DELETE .. WHERE pk
/// 7. ▸ after_delete   ctx: AfterDelete (soft delete: `item` has `deleted_at` set)
/// 8. respond 204
///
/// The code is shared with `force_delete` (`handlers/item_delete.rs`).
pub async fn delete<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &Delete<S>) -> Result<Outcome, Halt> {
    item_delete::run(ctx, parts(cfg)).await
}

/// The steps of `delete` for this config, in order.
pub fn describe_delete<S: Send + Sync + 'static>(cfg: &Delete<S>, info: &EndpointInfo) -> Vec<Step> {
    item_delete::describe(parts(cfg), info)
}

fn parts<S>(cfg: &Delete<S>) -> ItemDelete<'_, S> {
    ItemDelete {
        common: &cfg.common,
        before_query: &cfg.before_query,
        after_query: &cfg.after_query,
        before_delete: &cfg.before_delete,
        after_delete: &cfg.after_delete,
        force: false,
    }
}
