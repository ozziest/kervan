//! `tools/call`: the arguments become a real HTTP request for the route, sent to the app's own
//! router. The route's middlewares, rules, cache and rate limits run as for any client.

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Request, header};
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use super::McpCall;
use super::catalog::Tool;
use super::schema::Encoding;

/// Headers of the MCP request that are about MCP or the transport, not about the caller. The
/// rest (`accept-language`, cookies, your own API key headers...) reach the route.
const NOT_FORWARDED: &[&str] = &[
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "accept",
    "accept-encoding",
    "origin",
    "mcp-protocol-version",
    "mcp-method",
    "mcp-name",
    "mcp-session-id",
    "last-event-id",
];

/// A response body larger than this is cut off: a model does not need it whole.
const MAX_RESPONSE: usize = 8 * 1024 * 1024;

/// What the route answered.
pub(crate) struct Answer {
    pub status: u16,
    pub reason: &'static str,
    pub text: String,
    pub json: Option<Value>,
}

/// Runs `tool` with `arguments`. `Err` is a tool error the model should read (bad arguments).
pub(crate) async fn call(
    router: &axum::Router,
    tool: &Tool,
    arguments: &Value,
    headers: &HeaderMap,
    strip_authorization: bool,
    call: McpCall,
    peer: Option<axum::extract::ConnectInfo<std::net::SocketAddr>>,
) -> Result<Answer, String> {
    let empty = Map::new();
    let arguments = match arguments {
        Value::Null => &empty,
        Value::Object(map) => map,
        _ => return Err("`arguments` must be an object.".into()),
    };
    for key in arguments.keys() {
        let known = tool.input.path.contains(key)
            || tool.input.query.iter().any(|(name, _)| name == key)
            || (key == "body" && tool.input.body.is_some());
        if !known {
            return Err(format!("unknown argument `{key}`."));
        }
    }
    let uri = uri(tool, arguments)?;
    let mut request = Request::builder().method(tool.method.clone()).uri(&uri);
    for (name, value) in headers {
        let lower = name.as_str();
        if NOT_FORWARDED.contains(&lower) || (strip_authorization && lower == "authorization") {
            continue;
        }
        request = request.header(name, value);
    }
    request = request.header(header::ACCEPT, HeaderValue::from_static("application/json"));
    let body = match arguments.get("body") {
        Some(body) if !body.is_null() => {
            request = request.header(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            Body::from(body.to_string())
        }
        _ => Body::empty(),
    };
    let mut request = request
        .body(body)
        .map_err(|e| format!("the arguments do not make a valid request: {e}"))?;
    request.extensions_mut().insert(call);
    if let Some(peer) = peer {
        request.extensions_mut().insert(peer);
    }
    let response = match router.clone().oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let status = response.status();
    let is_json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    let bytes = axum::body::to_bytes(response.into_body(), MAX_RESPONSE)
        .await
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let json = if is_json { serde_json::from_slice(&bytes).ok() } else { None };
    Ok(Answer { status: status.as_u16(), reason: status.canonical_reason().unwrap_or(""), text, json })
}

/// The path with its parameters filled in, then the query string.
fn uri(tool: &Tool, arguments: &Map<String, Value>) -> Result<String, String> {
    let mut path = tool.path.clone();
    for name in &tool.input.path {
        let value = arguments
            .get(name)
            .ok_or_else(|| format!("missing argument `{name}`."))?;
        let text = scalar(value).ok_or_else(|| format!("`{name}` must be a string, number or boolean."))?;
        if text.is_empty() {
            return Err(format!("`{name}` must not be empty."));
        }
        path = path.replace(&format!("{{{name}}}"), &encode(&text));
    }
    let mut pairs = Vec::new();
    for (name, encoding) in &tool.input.query {
        let Some(value) = arguments.get(name).filter(|v| !v.is_null()) else {
            continue;
        };
        let text = match (encoding, value) {
            (Encoding::Json, value) => value.to_string(),
            (Encoding::Csv, Value::Array(items)) => {
                let parts: Option<Vec<String>> = items.iter().map(scalar).collect();
                parts
                    .ok_or_else(|| format!("`{name}` must be a list of strings or numbers."))?
                    .join(",")
            }
            (_, value) => scalar(value).ok_or_else(|| format!("`{name}` must be a string, number or boolean."))?,
        };
        pairs.push(format!("{}={}", encode(name), encode(&text)));
    }
    if !pairs.is_empty() {
        path.push('?');
        path.push_str(&pairs.join("&"));
    }
    Ok(path)
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Percent-encodes everything but the unreserved characters (RFC 3986), so an argument can
/// never add a path segment or a query parameter.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The `tools/call` result. `structured`: whether `structuredContent` may hold any JSON value
/// (2026-07-28) or only an object (earlier revisions).
pub(crate) fn result(answer: Answer, any_structured: bool) -> Value {
    let failed = answer.status >= 400;
    let text = if answer.text.is_empty() || failed {
        let status = format!("HTTP {} {}", answer.status, answer.reason);
        if answer.text.is_empty() { status } else { format!("{status}\n{}", answer.text) }
    } else {
        answer.text
    };
    let mut result = json!({ "content": [{ "type": "text", "text": text }], "isError": failed });
    if let Some(value) = answer.json
        && !failed
        && (any_structured || value.is_object())
    {
        result["structuredContent"] = value;
    }
    result
}

/// A tool error the model reads (bad arguments).
pub(crate) fn tool_error(message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::schema::Input;
    use axum::http::Method;

    fn tool() -> Tool {
        Tool {
            name: "t".into(),
            description: "d".into(),
            method: Method::GET,
            path: "/api/users/{id}".into(),
            input: Input {
                schema: Value::Null,
                path: vec!["id".into()],
                query: vec![
                    ("with".into(), Encoding::Csv),
                    ("q".into(), Encoding::Json),
                    ("page".into(), Encoding::Plain),
                ],
                body: None,
            },
            scopes: vec![],
        }
    }

    #[test]
    fn builds_the_uri() {
        let args = json!({ "id": 7, "with": ["posts", "tags"], "q": { "name": "a b" }, "page": 2 });
        let uri = uri(&tool(), args.as_object().unwrap()).unwrap();
        assert_eq!(uri, "/api/users/7?with=posts%2Ctags&q=%7B%22name%22%3A%22a%20b%22%7D&page=2");
    }

    #[test]
    fn an_argument_cannot_leave_its_segment() {
        let args = json!({ "id": "1/../admin?x=1" });
        assert_eq!(uri(&tool(), args.as_object().unwrap()).unwrap(), "/api/users/1%2F..%2Fadmin%3Fx%3D1");
        assert!(uri(&tool(), json!({}).as_object().unwrap()).is_err());
        assert!(uri(&tool(), json!({ "id": {} }).as_object().unwrap()).is_err());
    }

    #[test]
    fn results() {
        let ok = Answer { status: 200, reason: "OK", text: "[1]".into(), json: Some(json!([1])) };
        assert!(result(ok, false).get("structuredContent").is_none());
        let ok = Answer { status: 200, reason: "OK", text: "[1]".into(), json: Some(json!([1])) };
        assert_eq!(result(ok, true)["structuredContent"], json!([1]));
        let bad = Answer { status: 422, reason: "Unprocessable Entity", text: "{}".into(), json: Some(json!({})) };
        let bad = result(bad, true);
        assert_eq!(bad["isError"], true);
        assert_eq!(bad["content"][0]["text"], "HTTP 422 Unprocessable Entity\n{}");
    }
}
