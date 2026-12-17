//! What a route sees when it runs for an MCP tool call.

/// Set on the request of every MCP tool call: `ctx.req.mcp()`. A plain HTTP request never has
/// it (it is not a header, so no client can send it).
#[derive(Clone, Debug)]
pub struct McpCall {
    /// The profile (`McpProfile::name`) the call came through.
    pub profile: &'static str,
    /// The tool name.
    pub tool: String,
    /// The checked token, with `Api::mcp_auth`. The `Authorization` header is removed before the
    /// route runs (the token was issued for the MCP endpoint, not for the route), so a
    /// middleware reads who calls from here.
    pub token: Option<super::TokenInfo>,
}

impl crate::http::Request {
    /// The MCP call this request runs for; `None` for a plain HTTP request.
    pub fn mcp(&self) -> Option<&McpCall> {
        self.extension::<McpCall>()
    }

    /// The checked token of an MCP call (`Api::mcp_auth`); `None` otherwise.
    pub fn mcp_token(&self) -> Option<&super::TokenInfo> {
        self.mcp().and_then(|call| call.token.as_ref())
    }
}
