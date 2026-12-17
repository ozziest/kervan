use super::item_delete::{self, ItemDelete};
use super::shared::{Outcome, Step};
use crate::context::{EndpointInfo, ResourceCtx};
use crate::endpoints::ForceDelete;
use crate::error::Halt;

/// `DELETE /{path}/{id}/force`
///
/// 1. `query.base`     WHERE pk = {id} (soft-deleted rows included)
/// 2. ▸ before_query   ctx: ItemQuery
/// 3. `query.find`     → 404
/// 4. ▸ after_query    ctx: FoundItem
/// 5. ▸ before_delete  ctx: BeforeDelete
/// 6. `action.delete`  DELETE .. WHERE pk (always a real delete)
/// 7. ▸ after_delete   ctx: AfterDelete
/// 8. respond 204
///
/// The code is shared with `delete` (`handlers/item_delete.rs`).
pub async fn force_delete<S: Send + Sync + 'static>(
    ctx: ResourceCtx<S>,
    cfg: &ForceDelete<S>,
) -> Result<Outcome, Halt> {
    item_delete::run(ctx, parts(cfg)).await
}

/// The steps of `force_delete` for this config, in order.
pub fn describe_force_delete<S: Send + Sync + 'static>(cfg: &ForceDelete<S>, info: &EndpointInfo) -> Vec<Step> {
    item_delete::describe(parts(cfg), info)
}

fn parts<S>(cfg: &ForceDelete<S>) -> ItemDelete<'_, S> {
    ItemDelete {
        common: &cfg.common,
        before_query: &cfg.before_query,
        after_query: &cfg.after_query,
        before_delete: &cfg.before_delete,
        after_delete: &cfg.after_delete,
        force: true,
    }
}
