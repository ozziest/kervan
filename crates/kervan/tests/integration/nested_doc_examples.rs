//! The hook examples of the website page on nested writes, compiled as they are printed there
//! (with the tables of `nested_server_values`), so the page cannot drift from the API.

use crate::nested_server_values::{AppState, ITEMS, RESIDENTS, items, people};
use kervan::BeforeInsert;
use kervan::prelude::*;

type Nested = kervan::Nested<AppState>;
type NestedRow = kervan::NestedRow<AppState>;

struct User {
    org: String,
}

// docs-example: stamp_item
fn checklist() -> Nested {
    Nested::has_many(ITEMS, View::raw(&items::TABLE))
        .create([items::LABEL])
        .key(Key::uuid_v7())
        .position(items::SORT_ORDER)
        .before_each(stamp_item)
        .replace()
        .max_items(50)
}

async fn stamp_item(mut ctx: NestedRow) -> HookResult<NestedRow> {
    let user = ctx.req.require_actor::<User>()?;
    ctx.row.set(items::ORG, user.org.clone());
    Ok(ctx)
}

// docs-example: drop_empty
async fn drop_empty(mut ctx: BeforeInsert<AppState>) -> HookResult<BeforeInsert<AppState>> {
    if let Some(rows) = ctx.nested_rows_mut("checklist") {
        rows.retain(|row| {
            row.opt_str(items::LABEL)
                .ok()
                .flatten()
                .is_some_and(|label| !label.is_empty())
        });
    }
    let _linked = ctx.nested_keys("residents").len(); // the keys about to be linked
    Ok(ctx)
}

// docs-example: put_nested
fn residents() -> Nested {
    Nested::through(RESIDENTS, View::raw(&people::TABLE))
        .link()
        .max_items(20)
}

#[test]
fn the_examples_compile() {
    let _ = (checklist(), residents().replace(), drop_empty, stamp_item);
}
