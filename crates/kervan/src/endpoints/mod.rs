//! Endpoint builders. A builder only holds configuration (data); the flow lives in
//! `kervan::handlers`. A method that makes no sense for an endpoint type does not exist on it, so
//! `users.paginate(..).before_insert(..)` does not compile.
//!
//! The right shapes compile:
//!
//! ```no_run
//! use kervan::prelude::*;
//! # use kervan::schema::{Column, ColumnType, Table};
//! # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
//! # const TABLE: Table = Table::new("users", ID, &[ID]);
//! type BeforeInsert = kervan::BeforeInsert<()>;
//! type AfterInsert = kervan::AfterInsert<()>;
//! async fn hook(ctx: BeforeInsert) -> HookResult<BeforeInsert> { Ok(ctx) }
//! async fn event(_ctx: AfterInsert) -> TaskResult { Ok(()) }
//! let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
//! api.resource("users", &TABLE).insert().before_insert(hook).after_insert_event(event).after_commit_event(event);
//! ```
//!
//! A hook of another slot does not compile:
//!
//! ```compile_fail,E0631
//! use kervan::prelude::*;
//! # use kervan::schema::{Column, ColumnType, Table};
//! # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
//! # const TABLE: Table = Table::new("users", ID, &[ID]);
//! type AfterInsert = kervan::AfterInsert<()>;
//! async fn wrong_slot(ctx: AfterInsert) -> HookResult<AfterInsert> { Ok(ctx) }
//! let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
//! api.resource("users", &TABLE).insert().before_insert(wrong_slot);
//! ```
//!
//! An event (returns `TaskResult`) is not a hook:
//!
//! ```compile_fail,E0271
//! use kervan::prelude::*;
//! # use kervan::schema::{Column, ColumnType, Table};
//! # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
//! # const TABLE: Table = Table::new("users", ID, &[ID]);
//! type AfterInsert = kervan::AfterInsert<()>;
//! async fn an_event(_ctx: AfterInsert) -> TaskResult { Ok(()) }
//! let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
//! api.resource("users", &TABLE).insert().after_insert(an_event);
//! ```
//!
//! A slot of another endpoint type does not exist:
//!
//! ```compile_fail,E0599
//! use kervan::prelude::*;
//! # use kervan::schema::{Column, ColumnType, Table};
//! # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
//! # const TABLE: Table = Table::new("users", ID, &[ID]);
//! type BeforeInsert = kervan::BeforeInsert<()>;
//! async fn hook(ctx: BeforeInsert) -> HookResult<BeforeInsert> { Ok(ctx) }
//! let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
//! api.resource("users", &TABLE).paginate(PerPage { default: 10, min: 1, max: 10 }).before_insert(hook);
//! ```

mod bulk;
mod bulk_delete;
mod bulk_insert;
mod bulk_patch;
mod changing;
mod common;
mod cursor_paginate;
mod def;
mod delete;
mod filtered;
mod force_delete;
mod insert;
mod key;
mod link;
mod list_all;
pub(crate) mod nested;
mod paginate;
mod patch;
mod read;
mod search;
mod show;
mod update;
mod upsert;
mod write;

pub use bulk::{BulkEndpoint, BulkLimit};
pub use bulk_delete::BulkDelete;
pub(crate) use bulk_delete::bulk_delete;
pub use bulk_insert::BulkInsert;
pub(crate) use bulk_insert::bulk_insert;
pub use bulk_patch::BulkPatch;
pub(crate) use bulk_patch::bulk_patch;
pub use changing::{ChangingEndpoint, Invalidation};
pub use common::{Endpoint, EndpointCommon, ScopedEndpoint};
pub use cursor_paginate::CursorPaginate;
pub(crate) use cursor_paginate::cursor_paginate;
pub use def::EndpointDef;
pub use delete::Delete;
pub(crate) use delete::delete;
pub use filtered::{FilteredEndpoint, WhereRules};
pub use force_delete::ForceDelete;
pub(crate) use force_delete::force_delete;
pub use insert::Insert;
pub(crate) use insert::insert;
pub use key::Key;
pub(crate) use link::link;
pub use link::{Link, LinkAction};
pub use list_all::ListAll;
pub(crate) use list_all::list_all;
pub use nested::Nested;
pub use paginate::Paginate;
pub(crate) use paginate::paginate;
pub use patch::Patch;
pub(crate) use patch::patch;
pub use read::ReadEndpoint;
pub use search::Search;
pub(crate) use search::search;
pub use show::Show;
pub(crate) use show::show;
pub use update::Update;
pub(crate) use update::update;
pub use upsert::Upsert;
pub(crate) use upsert::upsert;
pub use write::{WriteEndpoint, WriteParts};
