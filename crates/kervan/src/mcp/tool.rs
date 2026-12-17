//! `.mcp(..)` on a route: the tool's description and where it is offered.

use super::McpProfile;

/// What `.mcp(..)` says about one route. A plain description is enough:
/// `users.show().mcp("Shows one user by id.")`; the rest is optional:
///
/// ```ignore
/// users.delete().mcp(
///     McpTool::new("Deletes a user. Their posts stay.")
///         .profile(STAFF)                 // else: the default profile
///         .name("delete_user")            // else: from the method and path
///         .requires_scope("users:write"), // with Api::mcp_auth
/// );
/// ```
#[derive(Clone, Debug)]
pub struct McpTool {
    pub(crate) description: String,
    pub(crate) name: Option<&'static str>,
    pub(crate) profiles: Vec<McpProfile>,
    pub(crate) scopes: Vec<&'static str>,
}

impl McpTool {
    /// The description the model reads to choose the tool. Required and not empty
    /// (`KERVAN-E063`): say what it does and what it does not.
    pub fn new(description: impl Into<String>) -> Self {
        Self { description: description.into(), name: None, profiles: Vec::new(), scopes: Vec::new() }
    }

    /// The tool name (replaces). Default: the method and the path, `get_api_users_id` for
    /// `GET /api/users/{id}`. Letters, digits, `_`, `-` and `.`, at most 128 (`KERVAN-E064`).
    pub fn name(mut self, name: &'static str) -> Self {
        self.name = Some(name);
        self
    }

    /// Offers the tool in `profile` (appends). Without any, it is offered in the default one.
    pub fn profile(mut self, profile: McpProfile) -> Self {
        self.profiles.push(profile);
        self
    }

    /// An OAuth scope the token must carry (appends; with `Api::mcp_auth`).
    pub fn requires_scope(mut self, scope: &'static str) -> Self {
        self.scopes.push(scope);
        self
    }
}

impl From<&str> for McpTool {
    fn from(description: &str) -> Self {
        Self::new(description)
    }
}

impl From<String> for McpTool {
    fn from(description: String) -> Self {
        Self::new(description)
    }
}

/// A route's MCP setting.
#[derive(Clone, Debug, Default)]
pub(crate) enum McpSetting {
    /// Neither `.mcp(..)` nor `.no_mcp()`: offered only by `.all_routes()` profiles.
    #[default]
    Unset,
    /// `.no_mcp()`: never a tool.
    Off,
    Tool(McpTool),
}
