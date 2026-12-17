+++
title = "MCP"
description = "Let models call your routes as tools: profiles say which routes and methods, every tool has a description you write, and each call runs the route as an HTTP request."
+++

MCP (the Model Context Protocol) lets a model in an MCP client, such as Claude, VS Code or
Cursor, call your API. Kervan can serve your routes as MCP **tools**. Your API needs no LLM: the
model runs in the client.

Nothing is offered until you ask, and a route becomes a tool only through a line you wrote.

## Profiles

A **profile** is one MCP endpoint, at `{prefix}/mcp/{name}`, and says which routes it offers.
The golden app has two:

```rust golden=src/mcp.rs#mcp_profiles
```

A new profile lets only `GET` through. You widen it with `.methods(..)` and narrow it with
`.exclude("/api/admin/*")`. The first profile in `api.mcp_profiles(..)` is the default.

Three presets offer **every route** of the app, within their methods:

| Preset | Methods | What a model can do |
|---|---|---|
| `mcp::RESTRICTED` | `GET` | read |
| `mcp::CAUTIOUS` | `GET`, `POST` | read and add; nothing that exists is changed or deleted |
| `mcp::AUTO` | all | everything the caller may do, deletes included |

Your own profile offers every route with `.all_routes()`. Without it, the profile offers only the
routes that name it.

## Tools

A route says it is a tool, and what it does:

```rust
tags.show().mcp("Shows one tag by its numeric id.");             // the default profile
tags.insert().mcp(McpTool::new("Adds a tag.").profile(EDITOR));  // a named profile
tags.delete().no_mcp();                                          // never, even with all_routes()
```

**Every tool needs a description.** The model chooses tools by reading it. A route that a
profile offers without one stops the build (`KERVAN-E063`), and the error lists every such route.
Say what the tool does and what it does not.

`cargo run -- kervan mcp tools` prints every profile and its tools:

```text
POST /api/mcp/reader  reader (GET; routes that name it)
  get_api_tags  →  GET /api/tags
  get_api_tags_id  →  GET /api/tags/{id}
POST /api/mcp/editor  editor (GET, POST, PATCH; routes that name it)
  ...
```

- **Names** come from the method and path (`GET /api/tags/{id}` is `get_api_tags_id`), or from
  `McpTool::new(..).name("find_tag")`.
- **Arguments** come from the route's [OpenAPI](01-openapi-and-docs-ui.md) operation, so the
  tool and the document always agree. Path and query parameters are arguments, and the request
  body is the `body` argument.
- **Bulk endpoints** are tools like any route: `POST /api/users/bulk` is `post_api_users_bulk`,
  and its `body` argument is `{"items": [..]}`. `bulk_insert` is a `POST`, so `mcp::CAUTIOUS`
  offers it; `bulk_patch`, `bulk_delete` and `bulk_force_delete` need a profile that lets `PATCH` or `DELETE` through.
  One call writes every row or none, within `.max_items(n)`.
- **Hints** tell the client what a tool changes: `GET` is read-only, and `PUT`, `PATCH` and
  `DELETE` are destructive.

## A tool call is an HTTP request

When a model calls a tool, Kervan builds the HTTP request and sends it to your own routes. The
route's middlewares, rules, hooks, cache and rate limits all run, exactly as for any client.
The model reads the route's answer. An error comes back as a tool error that starts with its
status, such as `HTTP 404 Not Found`, followed by the route's error body.

## Who calls: tokens

There are two ways.

**The API's own token.** Without `mcp_auth`, the MCP client sends the same `Authorization` header
an HTTP client would. The user puts the token in the client's settings once. Your middlewares
check it as they always do.

**OAuth, like the big MCP servers.** With `api.mcp_auth(..)`, the client opens a login page the
first time, receives a token, and sends it with every call. Kervan neither issues nor stores
tokens: your authorization server does, and your function says what a token is:

```rust
api.mcp_auth(
    McpAuth::new("https://api.example.com", verify_token)
        .authorization_server("https://auth.example.com"),
);

async fn verify_token(token: String, state: Arc<AppState>) -> Result<TokenInfo, TokenError> {
    // check a JWT, or look the token up in your database
}
```

When the tokens are JWTs, Kervan can check them for you with the same keys a
[JWT guard](../03-business-logic/05-authentication.md) uses (feature `jwt`). The token's `aud`
must be the MCP endpoint's URL, and its scopes come from `scope` or `scp`:

```rust
api.mcp_auth(
    McpAuth::jwt("https://api.example.com", JwtKeys::jwks("https://auth.example.com/.well-known/jwks.json"), "https://auth.example.com")
        .authorization_server("https://auth.example.com"),
);
```

Kervan applies the rules of the MCP specification to every token, whatever your function returns:

- The token is read only from the `Authorization` header. A token in the URL is refused.
- A token issued for another service (its audience lacks this endpoint) or an expired token gets
  `401`. The answer tells the client where to log in.
- A tool can require scopes: `McpTool::new(..).requires_scope("tags:write")`. A token without
  them gets `403`, with the scopes it needs.
- The token is **not** passed on to the route. A middleware reads who calls from
  `ctx.req.mcp_token()`. A middleware that reads only the bearer token refuses the call, so a
  forgotten check fails closed.

## Connecting a client

Over HTTP, give the client the endpoint URL, for example `https://api.example.com/api/mcp/reader`.

For a local client that starts a command, use stdio:

```text
cargo run -- kervan mcp serve reader
```

The token comes from `KERVAN_MCP_TOKEN`. To try the endpoints without a model, use the
[MCP Inspector](https://modelcontextprotocol.io/docs/tools/inspector):

```text
npx @modelcontextprotocol/inspector --cli http://localhost:3000/api/mcp/reader --transport http --method tools/list
```

## Limits

- Tools only: no MCP resources or prompts.
- Responses are JSON, never streamed.
- A browser page may call an MCP endpoint only from an origin listed in `api.mcp_origins([..])`.
