//! Built-in endpoint flows. Each endpoint type is one plain async function that reads top to
//! bottom; there is no phase list. The canonical way to learn what an endpoint does is to read
//! its function here.
//!
//! Next to each handler, `describe_*` lists the same steps for `kervan routes --explain`. Kervan's
//! test suite checks that the recorded steps of a real request equal `describe_*`.

mod bulk;
mod bulk_delete;
mod bulk_insert;
mod bulk_patch;
mod cursor_paginate;
mod delete;
mod filtered;
mod force_delete;
mod insert;
mod item_delete;
mod item_write;
mod link;
mod list_all;
mod nested;
mod paginate;
mod patch;
mod search;
mod shared;
mod show;
mod update;
mod upsert;

pub use bulk_delete::{bulk_delete, describe_bulk_delete};
pub use bulk_insert::{bulk_insert, describe_bulk_insert};
pub use bulk_patch::{bulk_patch, describe_bulk_patch};
pub use cursor_paginate::{cursor_paginate, describe_cursor_paginate};
pub use delete::{delete, describe_delete};
pub use filtered::{delete_where, describe_delete_where, describe_patch_where, patch_where};
pub use force_delete::{describe_force_delete, force_delete};
pub use insert::{describe_insert, insert};
pub use link::{describe_link, link};
pub use list_all::{describe_list_all, list_all};
pub use paginate::{describe_paginate, paginate};
pub use patch::{describe_patch, patch};
pub use search::{describe_search, search};
pub use shared::{Outcome, Step};
pub(crate) use shared::{not_found_on, parse_param, slot_steps, unacceptable_param};
pub use show::{describe_show, show};
pub use update::{describe_update, update};
pub use upsert::{describe_upsert, upsert};
