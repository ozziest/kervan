//! MCP (Model Context Protocol): the app's routes as tools a model can call, on
//! `{prefix}/mcp/{profile}`. Nothing is offered unless the app asks:
//!
//! ```ignore
//! api.mcp_profiles(mcp::RESTRICTED, []);                   // every GET route, as a tool
//! users.paginate(..).mcp("Lists users, newest first.");     // the model reads this
//! users.delete().no_mcp();                                  // never a tool
//! ```
//!
//! - `profile`: `McpProfile`, which routes and methods one endpoint offers; the presets
//!   `RESTRICTED`, `CAUTIOUS`, `AUTO`.
//! - `tool`: `.mcp(..)` on a route; every offered route needs a description (`KERVAN-E063`).
//! - `catalog`: build time, profiles × routes → tools, input schemas from the OpenAPI document.
//! - `dispatch`: a tool call is a real HTTP request to the app's own router, so the route's
//!   middlewares, rules, cache and rate limits all run.
//! - `auth`: `McpAuth`, OAuth bearer tokens (`KERVAN-E065`).
//! - `protocol`, `server`: JSON-RPC over Streamable HTTP (JSON responses) and stdio, for the
//!   2026-07-28 revision and the earlier ones with `initialize`.

mod auth;
mod call;
pub(crate) mod catalog;
mod dispatch;
mod profile;
mod protocol;
mod schema;
pub(crate) mod server;
mod tool;

pub use auth::{McpAuth, TokenError, TokenInfo};
pub use call::McpCall;
pub use profile::{AUTO, CAUTIOUS, McpMethod, McpProfile, RESTRICTED};
pub(crate) use tool::McpSetting;
pub use tool::McpTool;
