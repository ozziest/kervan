//! `use kervan::prelude::*;` brings what resource, hook and main files need.
//!
//! Context types (`BeforeInsert`, ...) are deliberately **not** here: projects alias them once
//! with their `AppState` (`pub type BeforeInsert = kervan::BeforeInsert<AppState>;`) and import the
//! aliases, so there is no name clash.

pub use crate::app::{Api, AppConfig, Resource};
pub use crate::cache::{Cache, CacheScope, MemoryStore};
pub use crate::db::{Database, Db};
pub use crate::documentation::{DocumentedMiddleware, RouteDocument, SecurityScheme, Shape};
pub use crate::endpoints::{
    BulkEndpoint, ChangingEndpoint, Endpoint, FilteredEndpoint, Key, Nested, ReadEndpoint, ScopedEndpoint,
    WriteEndpoint,
};
pub use crate::error::{ApiError, Halt, HookResult, TaskResult};
pub use crate::form::Form;
pub use crate::http::{Request, Response, StatusCode, UploadedFile};
pub use crate::i18n::Messages;
pub use crate::include::{Include, IncludeQuery};
pub use crate::inspector::Inspector;
pub use crate::mcp::{self, McpAuth, McpMethod, McpProfile, McpTool, TokenError, TokenInfo};
pub use crate::parents::Parent;
pub use crate::policy::{Action, ActorCtx, ActorResult, Deny, Policy, PolicyCtx, PolicyResult};
pub use crate::query::{Op, Ops, Order, PerPage, SelectQuery, asc, desc};
pub use crate::record::{FromRecord, IntoRecord, Record, Row};
pub use crate::route;
pub use crate::rules::Rules;
pub use crate::schema::{Column, ColumnType, Table};
pub use crate::scope::{Scope, ScopeCtx, ScopeResult};
pub use crate::search::SearchIndex;
pub use crate::view::View;
pub use serde_json::{Map, Value, json};
