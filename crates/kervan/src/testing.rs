//! An in-process HTTP client for integration tests. No port is opened.
//!
//! ```ignore
//! let client = app.test_client();   // same as TestClient::new(&app)
//! let res = client.post("/api/users", json!({ "name": "Ada" })).await;
//! assert_eq!(res.status, 201);
//!
//! let admin = client.with_header("authorization", "Bearer secret");   // every request sends it
//! assert_eq!(admin.delete("/api/users/1").await.status, 204);
//!
//! // MCP (2026-07-28): the result is in `body["result"]`, a protocol error in `body["error"]`.
//! let res = client.mcp_call("/api/mcp/restricted", "get_api_users_id", json!({ "id": 1 })).await;
//! assert_eq!(res.body["result"]["isError"], false);
//! ```

use axum::body::Body;
use axum::http::{Method, Request as HttpRequest};
use serde_json::Value;
use tower::ServiceExt;

use crate::app::BuiltApp;

#[derive(Clone)]
pub struct TestClient {
    router: axum::Router,
    headers: Vec<(String, String)>,
    peer: Option<std::net::SocketAddr>,
}

/// A response with the body parsed as JSON (`Value::Null` when empty or not JSON).
#[derive(Debug)]
pub struct TestResponse {
    pub status: u16,
    pub headers: axum::http::HeaderMap,
    pub body: Value,
    pub text: String,
}

impl TestResponse {
    /// A response header as text (`None` when missing or not text).
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    }

    /// The `x-kervan-steps` header (needs `AppConfig { steps_header: true, .. }`).
    pub fn steps(&self) -> Vec<String> {
        self.headers
            .get("x-kervan-steps")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| serde_json::from_str(v).ok())
            .unwrap_or_default()
    }
}

impl TestClient {
    pub fn new<S: Send + Sync + 'static>(app: &BuiltApp<S>) -> Self {
        Self { router: app.router(), headers: Vec::new(), peer: None }
    }

    /// A copy of this client that sends `name: value` on every request (e.g. `authorization`).
    pub fn with_header(&self, name: &str, value: &str) -> Self {
        let mut client = self.clone();
        client.headers.push((name.to_string(), value.to_string()));
        client
    }

    /// A copy of this client whose requests come from the TCP address `ip` (as a real server
    /// sees it), e.g. to test `AppConfig::client_ip` or rate limits by IP.
    pub fn from_peer(&self, ip: &str) -> Self {
        let mut client = self.clone();
        client.peer = ip
            .parse::<std::net::IpAddr>()
            .ok()
            .map(|ip| (ip, 40000).into());
        client
    }

    pub async fn get(&self, path: &str) -> TestResponse {
        self.send(Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> TestResponse {
        self.send(Method::POST, path, Some(body)).await
    }

    pub async fn put(&self, path: &str, body: Value) -> TestResponse {
        self.send(Method::PUT, path, Some(body)).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> TestResponse {
        self.send(Method::PATCH, path, Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> TestResponse {
        self.send(Method::DELETE, path, None).await
    }

    /// A `DELETE` with a JSON body (`bulk_delete`: `{"ids": [..]}`).
    pub async fn delete_json(&self, path: &str, body: Value) -> TestResponse {
        self.send(Method::DELETE, path, Some(body)).await
    }

    /// An MCP request (revision 2026-07-28) to the endpoint at `path`, with the `_meta` fields
    /// and headers the revision requires.
    pub async fn mcp_request(&self, path: &str, method: &str, params: Value) -> TestResponse {
        let mut params = match params {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        params.insert(
            "_meta".into(),
            serde_json::json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": { "name": "kervan-test", "version": "0" },
            }),
        );
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut client = self
            .with_header("mcp-protocol-version", "2026-07-28")
            .with_header("mcp-method", method)
            .with_header("accept", "application/json, text/event-stream");
        if let Some(name) = name {
            client = client.with_header("mcp-name", &name);
        }
        let body = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        client.post(path, body).await
    }

    /// `tools/call` of `tool` with `arguments` on the MCP endpoint at `path`.
    pub async fn mcp_call(&self, path: &str, tool: &str, arguments: Value) -> TestResponse {
        self.mcp_request(path, "tools/call", serde_json::json!({ "name": tool, "arguments": arguments }))
            .await
    }

    /// Sends raw bytes as JSON (for malformed-body tests).
    pub async fn send_raw(&self, method: Method, path: &str, body: impl Into<Body>) -> TestResponse {
        self.send_typed(method, path, "application/json", body)
            .await
    }

    /// Sends an `application/x-www-form-urlencoded` body, e.g. `"name=Ada&age=36"`.
    pub async fn send_form(&self, method: Method, path: &str, body: &str) -> TestResponse {
        self.send_typed(method, path, "application/x-www-form-urlencoded", body.to_string())
            .await
    }

    /// Sends `body` with the given `content-type`.
    pub async fn send_typed(
        &self,
        method: Method,
        path: &str,
        content_type: &str,
        body: impl Into<Body>,
    ) -> TestResponse {
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(path)
            .header("content-type", content_type);
        for (name, value) in &self.headers {
            request = request.header(name.as_str(), value.as_str());
        }
        if let Some(peer) = self.peer {
            request = request.extension(axum::extract::ConnectInfo(peer));
        }
        let request = request.body(body.into());
        match request {
            Ok(request) => self.call(request).await,
            Err(e) => failed(format!("invalid test request: {e}")),
        }
    }

    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> TestResponse {
        let body = body
            .map(|b| Body::from(b.to_string()))
            .unwrap_or_else(Body::empty);
        self.send_raw(method, path, body).await
    }

    async fn call(&self, request: HttpRequest<Body>) -> TestResponse {
        let response = match self.router.clone().oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        TestResponse { status, headers, body, text }
    }
}

fn failed(message: String) -> TestResponse {
    TestResponse { status: 0, headers: Default::default(), body: Value::Null, text: message }
}
