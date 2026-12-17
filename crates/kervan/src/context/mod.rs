//! Context types: one per hook slot. Each carries the common fields
//! (`req`, `db`, `state`, `endpoint`) plus what its slot guarantees, so there is no
//! "is this field filled here?" question.
//!
//! | Endpoint | Slot | Context | Extra fields |
//! |---|---|---|---|
//! | insert | before_insert | `BeforeInsert` | `form` |
//! | insert | after_insert | `AfterInsert` | `form`, `item` |
//! | paginate | before_query | `ListQuery` | `query`, `page: Some(..)` |
//! | paginate | after_query | `PageResult` | `result` |
//! | cursor_paginate | before_query | `ListQuery` | `query`, `page: None` |
//! | cursor_paginate | after_query | `CursorResult` | `result` |
//! | list_all | before_query | `ListQuery` | `query`, `page: None` |
//! | list_all | after_query | `AllResult` | `result: Vec<Record>` |
//! | show | before_query | `ShowQuery` | `query` |
//! | show | after_query | `ShowResult` | `item` |
//! | update, delete | before_query | `ItemQuery` | `query` |
//! | update, delete | after_query | `FoundItem` | `query`, `item` |
//! | update | before_update | `BeforeUpdate` | `item`, `form` |
//! | update | after_update | `AfterUpdate` | `item`, `form` |
//! | delete | before_delete | `BeforeDelete` | `item` |
//! | delete | after_delete | `AfterDelete` | `item` |
//! | attach, detach, sync | before_link | `BeforeLink` | `parent`, `linked`, `attach`, `detach`, `values` |
//! | insert `.nested(..)` | input | `NestedInput<S, T>` | `name`, `body: T`, `parent` |
//! | insert `.nested(..)` | before_each | `NestedRow` | `name`, `index`, `parent`, `row` |
//! | insert `.nested(..)` | before_write, after_write | `NestedRows` | `name`, `parent`, `rows` |
//! | attach, detach, sync | after_link | `AfterLink` | `parent`, `attached`, `detached` |
//!
//! `after_commit_event` receives the endpoint's last context: `AfterInsert`, `PageResult`, `CursorResult`, `AllResult`,
//! `ShowResult`, `AfterUpdate`, `AfterDelete` or `AfterLink`.

mod delete;
mod endpoint_info;
mod insert;
mod item;
mod link;
mod list;
mod nested;
mod request;
mod sent;
mod show;
mod testing;
mod update;

pub use delete::{AfterDelete, BeforeDelete};
pub use endpoint_info::{EndpointInfo, EndpointKind};
pub use insert::{AfterInsert, BeforeInsert};
pub use item::{FoundItem, ItemQuery};
pub use link::{AfterLink, BeforeLink};
pub use list::{AllResult, CursorResult, ListQuery, PageResult};
pub use nested::{NestedInput, NestedRow, NestedRows};
pub use request::{RequestCtx, ResourceCtx};
pub(crate) use sent::NestedPayload;
pub use show::{ShowQuery, ShowResult};
pub use update::{AfterUpdate, BeforeUpdate};
