//! MCP: the routes a model may call as tools, on `/api/mcp/{profile}`. A route is a tool only
//! when its own line says `.mcp(..)` (see `src/tables/tags.rs`); these profiles say where.
//!
//! No `api.mcp_auth(..)` here: an MCP client sends the same `Authorization` header an HTTP client
//! would, and each route's middlewares decide (`admin_only` still guards what it guards).

use kervan::mcp::McpMethod::{Get, Patch, Post};
use kervan::prelude::*;

use crate::app::Api;

// docs:start mcp_profiles
/// For any model: reading only. The default profile: it offers the routes whose `.mcp(..)`
/// names no profile, and those that name it.
pub const READER: McpProfile = McpProfile::new("reader");

/// For trusted models: reading, adding and renaming, never deleting (no `Delete` below).
pub const EDITOR: McpProfile = McpProfile::new("editor").methods(&[Get, Post, Patch]);

pub fn endpoints(api: &mut Api) {
    api.mcp_profiles(READER, [EDITOR]); // /api/mcp/reader, /api/mcp/editor
}
// docs:end mcp_profiles
