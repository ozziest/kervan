//! JSON-RPC messages, for both protocol eras:
//!
//! - 2026-07-28: no handshake; every request names its version in
//!   `params._meta["io.modelcontextprotocol/protocolVersion"]`; `server/discover`; on HTTP the
//!   `MCP-Protocol-Version`, `Mcp-Method` and `Mcp-Name` headers must match the body.
//! - 2025-11-25, 2025-06-18, 2025-03-26: `initialize` first, then requests without `_meta`.
//!
//! The server keeps no state between messages, so both work on one endpoint.

use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use super::auth::Denied;
use super::catalog::Endpoint;
use super::dispatch;
use super::{McpCall, TokenInfo};

/// The revision without a handshake.
pub(crate) const MODERN: &str = "2026-07-28";
/// Revisions with `initialize`, newest first.
pub(crate) const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];

const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

/// How long a client may keep the tool list (2026-07-28 `ttlMs`).
const LIST_TTL_MS: u64 = 300_000;

/// What one message is answered with.
pub(crate) enum Reply {
    /// A notification: `202 Accepted` on HTTP, nothing on stdio.
    Accepted,
    Json(StatusCode, Value),
    /// Refused by the authorization rules (`403 insufficient_scope`).
    Denied(Denied),
}

/// One incoming message and what came with it.
pub(crate) struct Message<'a> {
    pub endpoint: &'a Endpoint,
    pub router: &'a axum::Router,
    pub server_info: &'a Value,
    /// The headers the route receives (on stdio: only the `KERVAN_MCP_TOKEN` one).
    pub headers: &'a HeaderMap,
    /// HTTP: the MCP headers must match the body. stdio has none.
    pub http: bool,
    pub token: Option<TokenInfo>,
    /// With `Api::mcp_auth`, the route runs without the token.
    pub strip_authorization: bool,
    pub peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
}

pub(crate) async fn handle(message: Message<'_>, body: Value) -> Reply {
    let Value::Object(object) = &body else {
        let why = if body.is_array() { "Batches are not supported." } else { "Not a JSON-RPC message." };
        return error(StatusCode::BAD_REQUEST, Value::Null, -32600, why, None);
    };
    let id = object.get("id").cloned();
    let method = object.get("method").and_then(Value::as_str);
    let (Some(method), true) = (method, object.get("jsonrpc") == Some(&json!("2.0"))) else {
        return error(StatusCode::BAD_REQUEST, id.unwrap_or(Value::Null), -32600, "Not a JSON-RPC request.", None);
    };
    let Some(id) = id else {
        return Reply::Accepted;
    };
    let params = object.get("params").cloned().unwrap_or(json!({}));
    let modern = params["_meta"].get(VERSION_KEY).cloned();
    if method == "initialize" || modern.is_none() {
        legacy(message, id, method, &params).await
    } else {
        current(message, id, method, &params, modern.unwrap_or(Value::Null)).await
    }
}

/// 2026-07-28.
async fn current(message: Message<'_>, id: Value, method: &str, params: &Value, version: Value) -> Reply {
    let bad = StatusCode::BAD_REQUEST;
    if version != json!(MODERN) {
        let data = json!({ "supported": supported(), "requested": version });
        return error(bad, id, -32022, "Unsupported protocol version", Some(data));
    }
    if message.http {
        let headers = message.headers;
        let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
        if header("mcp-protocol-version") != Some(MODERN) {
            return error(bad, id, -32020, "The MCP-Protocol-Version header does not match the request.", None);
        }
        if header("mcp-method") != Some(method) {
            return error(bad, id, -32020, "The Mcp-Method header does not match the request.", None);
        }
        if method == "tools/call" && header("mcp-name") != params["name"].as_str() {
            return error(bad, id, -32020, "The Mcp-Name header does not match the request.", None);
        }
    }
    if !params["_meta"][CAPABILITIES_KEY].is_object() {
        return error(bad, id, -32602, "Missing _meta client capabilities.", None);
    }
    let meta = json!({ "io.modelcontextprotocol/serverInfo": message.server_info });
    let cache_scope = if message.token.is_some() { "private" } else { "public" };
    let mut result = match method {
        "server/discover" => json!({
            "supportedVersions": supported(),
            "capabilities": { "tools": {} },
            "ttlMs": LIST_TTL_MS,
            "cacheScope": cache_scope,
        }),
        "tools/list" => json!({ "tools": listing(message.endpoint), "ttlMs": LIST_TTL_MS, "cacheScope": cache_scope }),
        "tools/call" => match call(&message, params, true).await {
            Ok(result) => result,
            Err(reply) => return reply.with_id(id),
        },
        _ => return error(StatusCode::NOT_FOUND, id, -32601, &format!("Unknown method `{method}`."), None),
    };
    result["resultType"] = json!("complete");
    result["_meta"] = meta;
    Reply::Json(StatusCode::OK, json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// 2025-11-25 and earlier.
async fn legacy(message: Message<'_>, id: Value, method: &str, params: &Value) -> Reply {
    if message.http
        && let Some(version) = message.headers.get("mcp-protocol-version")
        && !LEGACY.iter().any(|v| version.to_str().ok() == Some(v))
        && method != "initialize"
    {
        let data = json!({ "supported": supported(), "requested": version.to_str().unwrap_or("") });
        return error(StatusCode::BAD_REQUEST, id, -32600, "Unsupported protocol version", Some(data));
    }
    let result = match method {
        "initialize" => {
            let requested = params["protocolVersion"].as_str().unwrap_or("");
            let chosen = LEGACY
                .iter()
                .find(|v| **v == requested)
                .unwrap_or(&LEGACY[0]);
            json!({
                "protocolVersion": chosen,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": message.server_info,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": listing(message.endpoint) }),
        "tools/call" => match call(&message, params, false).await {
            Ok(result) => result,
            Err(reply) => return reply.with_id(id),
        },
        _ => return error(StatusCode::OK, id, -32601, &format!("Unknown method `{method}`."), None),
    };
    Reply::Json(StatusCode::OK, json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn listing(endpoint: &Endpoint) -> Vec<Value> {
    endpoint.tools.iter().map(|t| t.listing()).collect()
}

fn supported() -> Vec<&'static str> {
    std::iter::once(MODERN)
        .chain(LEGACY.iter().copied())
        .collect()
}

/// A failure before the tool ran; the id is filled in by the caller.
enum Failed {
    Protocol(StatusCode, i64, String),
    Denied(Denied),
}

impl Failed {
    fn with_id(self, id: Value) -> Reply {
        match self {
            Failed::Protocol(status, code, message) => error(status, id, code, &message, None),
            Failed::Denied(denied) => Reply::Denied(denied),
        }
    }
}

async fn call(message: &Message<'_>, params: &Value, any_structured: bool) -> Result<Value, Failed> {
    let Some(name) = params["name"].as_str() else {
        return Err(Failed::Protocol(StatusCode::BAD_REQUEST, -32602, "`name` is required.".into()));
    };
    let Some(tool) = message.endpoint.tool(name) else {
        return Err(Failed::Protocol(StatusCode::BAD_REQUEST, -32602, format!("Unknown tool: {name}")));
    };
    let needed = message.endpoint.scopes_of(tool);
    if let Some(token) = &message.token {
        let missing = needed.iter().any(|s| !token.scopes.contains(s));
        if missing {
            return Err(Failed::Denied(Denied::Forbidden(needed)));
        }
    }
    let call =
        McpCall { profile: message.endpoint.profile.name, tool: tool.name.clone(), token: message.token.clone() };
    let headers = message.headers;
    let arguments = params.get("arguments").unwrap_or(&Value::Null);
    let answer =
        dispatch::call(message.router, tool, arguments, headers, message.strip_authorization, call, message.peer).await;
    Ok(match answer {
        Ok(answer) => dispatch::result(answer, any_structured),
        Err(why) => dispatch::tool_error(&why),
    })
}

fn error(status: StatusCode, id: Value, code: i64, message: &str, data: Option<Value>) -> Reply {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    Reply::Json(status, json!({ "jsonrpc": "2.0", "id": id, "error": error }))
}
