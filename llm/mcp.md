# MCP

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

MCP (Model Context Protocol) lets a model in an MCP client (Claude, VS Code, Cursor...) call
routes as **tools**. The API needs no LLM: the client runs the model. Nothing is offered unless
the app registers profiles, and a route is a tool only through a line you wrote.

```rust golden=src/mcp.rs#mcp_profiles
/// For any model: reading only. The default profile: it offers the routes whose `.mcp(..)`
/// names no profile, and those that name it.
pub const READER: McpProfile = McpProfile::new("reader");

/// For trusted models: reading, adding and renaming, never deleting (no `Delete` below).
pub const EDITOR: McpProfile = McpProfile::new("editor").methods(&[Get, Post, Patch]);

pub fn endpoints(api: &mut Api) {
    api.mcp_profiles(READER, [EDITOR]); // /api/mcp/reader, /api/mcp/editor
}
```

- **Profiles.** `McpProfile::new(name)` is one endpoint, `{prefix}/mcp/{name}` (name: lowercase
  letters, digits, `_`, `-`). It lets only `GET` through until `.methods(&[McpMethod::Get, ..])`
  says otherwise (replaces). `.exclude("/api/admin/*")` leaves out a path as `kervan routes`
  prints it (`*` at the end: starts with; at most 8). `.all_routes()` offers every route, not only
  those that name it. `.requires_scopes(&[..])`: OAuth scopes for every tool of the profile.
  `api.mcp_profiles(default, [others])` registers them (replaces).
- **Presets** (`kervan::mcp::*`), all `.all_routes()`: `RESTRICTED` (GET), `CAUTIOUS` (GET,
  POST: nothing that exists is changed or deleted), `AUTO` (every method).
- **On a route:** `.mcp("description")` or `.mcp(McpTool::new("..").profile(P).name("x").requires_scope("s"))`,
  on every endpoint type and custom route (replaces). `.no_mcp()`: never a tool, not even in an
  `.all_routes()` profile.
- **Which profiles offer a route:** every profile it names (each must let its method through and
  not exclude it, else `KERVAN-E064`); with no profile named, the default one, if it lets the
  method through (else the route is simply not offered there); and every `.all_routes()` profile
  that lets it through.
- **Descriptions are required.** A route a profile offers without a description, or with an
  empty one, is `KERVAN-E063`, all of them listed in one error. The model chooses tools by it:
  say what it does and what it does not.
- **Tool names:** method and path, `GET /api/users/{id}` → `get_api_users_id`, or
  `McpTool::name(..)` (letters, digits, `_`, `-`, `.`; at most 128; unique per profile:
  `KERVAN-E064`).
- **Arguments** come from the route's OpenAPI operation, so the tool schema and the document never
  disagree: path parameters (required) and query parameters are top-level arguments (arrays are
  joined with `,`, `q` is a JSON value), the request body is the `body` argument. A custom route
  without `.doc(..)` takes its path parameters and, unless it is `GET` or `DELETE`, any JSON
  `body`. Unknown or missing arguments are a tool error; the route never runs.
- **Hints** from the method: `GET` read-only; `PUT`, `PATCH`, `DELETE` destructive; `PUT` and
  `DELETE` idempotent; never open-world.
- **A tool call is an HTTP request** to the app's own routes: middlewares, rules, hooks, cache and
  rate limits run as for any client. The answer is the route's body as text (`structuredContent`
  too when it is JSON); a status ≥ 400 is a tool error whose text starts with
  `HTTP 404 Not Found` and holds the route's error body.
- **What reaches the route:** every header of the MCP request except the transport ones
  (`content-type`, `accept`, `origin`, `mcp-*`...). Without `mcp_auth`, the caller's
  `Authorization` header reaches the route, and its middlewares decide as for HTTP.
  `ctx.req.mcp()` is `Some(McpCall { profile, tool, token })` on a tool call, `None` on HTTP (it is
  not a header; no client can send it).
- **Protocol:** Streamable HTTP, JSON responses (`POST`; `GET` and `DELETE` are 405). Both the
  2026-07-28 revision (no handshake; `_meta` protocol version, `server/discover`; the
  `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name` headers must match the body, else 400) and
  2025-11-25 / 2025-06-18 / 2025-03-26 (`initialize`, `ping`). Tools only: no resources or prompts.
  `serverInfo` is `openapi_base`'s `info.title` and `info.version`.
- **Origin:** a request with an `Origin` header not in `api.mcp_origins([..])` is 403 (DNS
  rebinding). MCP clients that are not browsers send none.
- **stdio** for local clients: `cargo run -- kervan mcp serve <profile>` reads JSON-RPC lines on
  stdin and answers on stdout; the caller's token comes from `KERVAN_MCP_TOKEN`.
  `kervan::logging::init` writes to stderr, so logs never mix into the protocol.
  `cargo run -- kervan mcp tools` prints every profile and its tools.

**Tokens (`api.mcp_auth`).** Kervan issues and stores no token: an authorization server you
choose does, and your function says what a token is.

```rust
api.mcp_auth(
    McpAuth::new("https://api.example.com", verify_token)   // where clients reach the app: scheme and host
        .authorization_server("https://auth.example.com"),  // who issues tokens (appends, at least one)
);

async fn verify_token(token: String, state: Arc<AppState>) -> Result<TokenInfo, TokenError> {
    // check a JWT, or look the token up
    Ok(TokenInfo { subject: "user:42".into(), audience: vec![..], scopes: vec![..], expires_at })
}
```

- Rules Kervan always applies, whatever `verify` returns: the token comes from
  `Authorization: Bearer` only (`access_token` in the query string is 400); no token, a refused
  one (`TokenError::Invalid`), an `audience` without this endpoint's URL
  (`{public url}{prefix}/mcp/{profile}`) or an `expires_at` in the past is 401 with
  `WWW-Authenticate: Bearer resource_metadata=".."`; `TokenError::Unavailable(reason)` is 503
  (the reason is logged); a tool whose scopes (profile's and tool's) the token lacks is 403 with
  `error="insufficient_scope", scope=".."`.
- `GET /.well-known/oauth-protected-resource{prefix}/mcp/{profile}` (outside the prefix) gives
  `resource`, `authorization_servers`, `scopes_supported`, `bearer_methods_supported`: the
  client learns where to log in from it.
- The route runs **without** the `Authorization` header (the token was issued for the MCP
  endpoint, it is not passed on). A middleware reads the caller from `ctx.req.mcp_token()`
  (`subject`, `scopes`); one that only reads `bearer_token()` refuses the call (401), which fails
  closed. Cached endpoints skip the cache for these calls.
- `public_url`: https, or http on `localhost`, `127.0.0.1`, `[::1]`; no path. These, an
  authorization server that is not https, none at all, `mcp_auth` without profiles, and a scope
  without `mcp_auth` are `KERVAN-E065`.
- stdio with `mcp_auth`: `KERVAN_MCP_TOKEN` is checked once at start by the same rules.
