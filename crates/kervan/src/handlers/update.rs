use super::item_write::{self, ItemWrite, RulesOn};
use super::shared::{Outcome, Step};
use crate::context::{EndpointInfo, ResourceCtx};
use crate::endpoints::Update;
use crate::error::Halt;

/// `PUT /{path}/{id}`
///
/// 1. `query.base`      WHERE pk = {id} [AND deleted_at IS NULL]
/// 2. ▸ before_query    ctx: ItemQuery
/// 3. `query.find`      → 404
/// 4. ▸ after_query     ctx: FoundItem
/// 5. `form.fillable`   body → form, only fillable keys
/// 6. `form.validate`   rules + column types on the form → 400 `{ errors }`
/// 7. `form.references` [.must_exist] → 400 `{ errors }`
/// 8. `form.touch`      [.touch]
/// 9. ▸ before_update   ctx: BeforeUpdate
/// 10. `action.update`   UPDATE .. WHERE pk RETURNING all columns → item (no SQL if the form is empty)
/// 11. ▸ after_update   ctx: AfterUpdate
/// 12. `view`         [.view | Resource::view | Api::map_records]
/// 13. respond 200 with the item
///
/// The code is shared with `patch` (`handlers/item_write.rs`); only step 6 differs.
pub async fn update<S: Send + Sync + 'static>(ctx: ResourceCtx<S>, cfg: &Update<S>) -> Result<Outcome, Halt> {
    item_write::run(ctx, parts(cfg)).await
}

/// The steps of `update` for this config, in order.
pub fn describe_update<S: Send + Sync + 'static>(cfg: &Update<S>, info: &EndpointInfo) -> Vec<Step> {
    item_write::describe(parts(cfg), info)
}

fn parts<S>(cfg: &Update<S>) -> ItemWrite<'_, S> {
    ItemWrite {
        common: &cfg.common,
        form: &cfg.form,
        references: &cfg.references,
        touch: cfg.touch,
        before_query: &cfg.before_query,
        after_query: &cfg.after_query,
        before_write: &cfg.before_update,
        after_write: &cfg.after_update,
        nested: &cfg.nested,
        nested_policies: &cfg.nested_policies,
        rules_on: RulesOn::Form,
    }
}
