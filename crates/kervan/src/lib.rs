//! # Kervan
//!
//! An explicit REST API framework on top of your database schema. Nothing runs unless a line of
//! your code asks for it: no folder scanning, no name derivation, no runtime reflection and no
//! macros in your code.
//!
//! - Schema: `kervan schema pull` writes `src/schema/*.rs` (`Table`, `Column` consts).
//! - `api.resource("users", &TABLE)` publishes a table; each `users.insert()`,
//!   `users.paginate(..)` ... statement adds one route.
//! - Each endpoint type is one plain async function in [`handlers`]; read it to know exactly
//!   what happens. `cargo run -- kervan routes --explain "<METHOD> <path>"` prints the same steps.
//! - Business logic lives in hooks: `async fn(ctx: BeforeInsert) -> HookResult<BeforeInsert>`.
//!
//! The guide for coding agents is `LLM.md` and the `llm/` folder; both ship in this crate (see
//! [`guide`]).
#![forbid(unsafe_code)]

pub mod app;
pub mod auth;
pub mod cache;
pub mod cli;
pub mod context;
pub mod db;
pub mod docs_ui;
pub mod documentation;
pub mod endpoints;
pub mod env;
pub mod error;
pub mod etag;
pub mod form;
pub mod guide;
pub mod handlers;
pub mod health;
pub mod hooks;
pub mod http;
pub mod i18n;
pub mod include;
pub mod inspector;
pub mod logging;
pub mod mcp;
pub mod metrics;
pub mod migrate;
pub(crate) mod openapi;
#[cfg(feature = "otel")]
pub mod otel;
pub mod parents;
pub mod policy;
pub mod prelude;
pub mod query;
pub mod rate_limit;
pub mod record;
#[cfg(feature = "redis")]
pub mod redis;
pub mod route;
pub mod rules;
pub mod schema;
pub mod scope;
pub mod search;
pub mod testing;
pub mod trace;
/// Types the generated row structs use, so a project needs no direct `chrono`, `uuid` or
/// `rust_decimal` dependency.
pub mod types {
    pub use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
    pub use rust_decimal::Decimal;
    pub use uuid::Uuid;
}
pub mod value;
pub mod view;

pub use app::{Api, AppConfig, BuiltApp, Resource};
pub use cache::{Cache, CacheStore, MemoryStore};
pub use context::{
    AfterDelete, AfterInsert, AfterLink, AfterUpdate, AllResult, BeforeDelete, BeforeInsert, BeforeLink, BeforeUpdate,
    CursorResult, EndpointInfo, EndpointKind, FoundItem, ItemQuery, ListQuery, NestedInput, NestedRow, NestedRows,
    PageResult, RequestCtx, ResourceCtx, ShowQuery, ShowResult,
};
pub use db::{Database, Db};
pub use endpoints::ChangingEndpoint;
pub use endpoints::{
    BulkDelete, BulkEndpoint, BulkInsert, BulkPatch, CursorPaginate, Delete, Endpoint, FilteredEndpoint, ForceDelete,
    Insert, Key, Link, LinkAction, ListAll, Nested, Paginate, Patch, ReadEndpoint, ScopedEndpoint, Search, Show,
    Update, WriteEndpoint,
};
pub use error::{ApiError, BuildError, BuildErrors, Error, Halt, HookResult, TaskResult};
pub use http::{ClientIp, ClientIpSource};
pub use inspector::Inspector;
#[cfg(feature = "redis")]
pub use redis::RedisStore;

/// Re-exported so projects do not need their own `serde_json` dependency for `json!`.
pub use record::{FromRecord, IntoRecord, Record, Row};
pub use serde_json;
