//! The built MCP side of an app: its endpoints over HTTP (Streamable HTTP, JSON responses only)
//! and over stdio (`cargo run -- kervan mcp serve <profile>`).

use std::sync::Arc;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};

use super::auth::{Denied, McpAuth};
use super::catalog::Endpoint;
use super::protocol::{self, Message, Reply};

/// Every path the MCP side serves, for the route conflict check.
pub(crate) fn paths(endpoints: &[Endpoint], auth: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for endpoint in endpoints {
        for method in ["POST", "GET", "DELETE"] {
            out.push((method.to_string(), endpoint.path.clone()));
        }
        if auth {
            out.push(("GET".to_string(), format!("{WELL_KNOWN}{}", endpoint.path)));
        }
    }
    out
}

pub(crate) struct Server<S> {
    pub endpoints: Vec<Endpoint>,
    pub auth: Option<McpAuth<S>>,
    /// `Api::mcp_origins`: browser pages allowed to call the endpoints.
    pub origins: Vec<&'static str>,
    pub server_info: Value,
    pub state: Arc<S>,
    pub body_limit: usize,
}

const WELL_KNOWN: &str = "/.well-known/oauth-protected-resource";

impl<S: Send + Sync + 'static> Server<S> {
    /// `{public url}{endpoint path}`: the resource a token must be issued for.
    pub(crate) fn resource(&self, endpoint: &Endpoint) -> Option<String> {
        self.auth
            .as_ref()
            .map(|a| format!("{}{}", a.public_url, endpoint.path))
    }

    fn metadata_url(&self, endpoint: &Endpoint) -> String {
        let base = self.auth.as_ref().map(|a| a.public_url).unwrap_or("");
        format!("{base}{WELL_KNOWN}{}", endpoint.path)
    }

    /// The `{prefix}/mcp/{profile}` routes (and the metadata documents) for `router`.
    pub(crate) fn routes(self: &Arc<Self>, inner: axum::Router) -> axum::Router {
        use axum::routing::{get, post};
        let mut router = axum::Router::new();
        for index in 0..self.endpoints.len() {
            let (server, inner) = (Arc::clone(self), inner.clone());
            let handler = move |request: axum::extract::Request| {
                let (server, inner) = (Arc::clone(&server), inner.clone());
                async move { server.post(index, &inner, request).await }
            };
            let path = self.endpoints[index].path.clone();
            router = router.route(&path, post(handler).get(not_allowed).delete(not_allowed));
            if self.auth.is_some() {
                let document = self.metadata(&self.endpoints[index]);
                let page = move || {
                    let document = document.clone();
                    async move { json_response(StatusCode::OK, &document) }
                };
                router = router.route(&format!("{WELL_KNOWN}{path}"), get(page));
            }
        }
        router
    }

    /// RFC 9728 protected resource metadata.
    fn metadata(&self, endpoint: &Endpoint) -> Value {
        let mut scopes: Vec<String> = Vec::new();
        for tool in &endpoint.tools {
            for scope in endpoint.scopes_of(tool) {
                if !scopes.contains(&scope) {
                    scopes.push(scope);
                }
            }
        }
        json!({
            "resource": self.resource(endpoint),
            "authorization_servers": self.auth.as_ref().map(|a| a.servers.clone()).unwrap_or_default(),
            "scopes_supported": scopes,
            "bearer_methods_supported": ["header"],
        })
    }

    async fn post(&self, index: usize, inner: &axum::Router, request: axum::extract::Request) -> Response {
        let endpoint = &self.endpoints[index];
        let (parts, body) = request.into_parts();
        let peer = parts
            .extensions
            .get::<ConnectInfo<std::net::SocketAddr>>()
            .cloned();
        // DNS rebinding: a browser page may only call from an origin the app lists.
        if let Some(origin) = parts.headers.get(header::ORIGIN) {
            let allowed = origin.to_str().is_ok_and(|o| self.origins.contains(&o));
            if !allowed {
                return rpc_error(StatusCode::FORBIDDEN, -32600, "This Origin may not call the MCP endpoint.");
            }
        }
        let token = match &self.auth {
            None => None,
            Some(auth) => {
                let checked = match auth.token(&parts.headers, parts.uri.query()) {
                    Ok(token) => {
                        let resource = self.resource(endpoint).unwrap_or_default();
                        auth.check(token, &resource, Arc::clone(&self.state)).await
                    }
                    Err(denied) => Err(denied),
                };
                match checked {
                    Ok(info) => Some(info),
                    Err(denied) => return self.denied(endpoint, denied),
                }
            }
        };
        let body = match axum::body::to_bytes(body, self.body_limit).await {
            Ok(bytes) => bytes,
            Err(_) => return rpc_error(StatusCode::PAYLOAD_TOO_LARGE, -32600, "The request body is too large."),
        };
        let Ok(body) = serde_json::from_slice::<Value>(&body) else {
            return rpc_error(StatusCode::BAD_REQUEST, -32700, "Parse error.");
        };
        let message = Message {
            endpoint,
            router: inner,
            server_info: &self.server_info,
            headers: &parts.headers,
            http: true,
            token,
            strip_authorization: self.auth.is_some(),
            peer,
        };
        match protocol::handle(message, body).await {
            Reply::Accepted => empty(StatusCode::ACCEPTED),
            Reply::Json(status, value) => json_response(status, &value),
            Reply::Denied(denied) => self.denied(endpoint, denied),
        }
    }

    fn denied(&self, endpoint: &Endpoint, denied: Denied) -> Response {
        let mut response = rpc_error(denied.status(), -32600, &denied.message());
        let scopes: Vec<&str> = endpoint.profile.scopes.to_vec();
        if let Some(challenge) = denied.challenge(&self.metadata_url(endpoint), &scopes)
            && let Ok(value) = HeaderValue::from_str(&challenge)
        {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, value);
        }
        response
    }

    /// `cargo run -- kervan mcp serve <profile>`: newline-delimited JSON-RPC on stdin/stdout.
    /// The caller's token comes from `KERVAN_MCP_TOKEN`: checked like an HTTP one with
    /// `Api::mcp_auth`, else sent to the routes as `Authorization: Bearer ..`.
    pub(crate) async fn stdio(&self, profile: &str, inner: axum::Router) -> Result<(), String> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let endpoint = self
            .endpoints
            .iter()
            .find(|e| e.profile.name == profile)
            .ok_or_else(|| format!("no MCP profile `{profile}` (the app has: {})", self.names()))?;
        let given = std::env::var("KERVAN_MCP_TOKEN")
            .ok()
            .filter(|t| !t.is_empty());
        let mut headers = HeaderMap::new();
        let token = match (&self.auth, given) {
            (Some(auth), Some(given)) => {
                let resource = self.resource(endpoint).unwrap_or_default();
                let info = auth
                    .check(&given, &resource, Arc::clone(&self.state))
                    .await
                    .map_err(|d| format!("KERVAN_MCP_TOKEN: {}", d.message()))?;
                Some(info)
            }
            (Some(_), None) => return Err("this app checks MCP tokens: set KERVAN_MCP_TOKEN.".into()),
            (None, Some(given)) => {
                let value = HeaderValue::from_str(&format!("Bearer {given}"))
                    .map_err(|_| "KERVAN_MCP_TOKEN is not a valid header value.".to_string())?;
                headers.insert(header::AUTHORIZATION, value);
                None
            }
            (None, None) => None,
        };
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        let mut out = tokio::io::stdout();
        while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Err(_) => Some(
                    json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error." } }),
                ),
                Ok(body) => {
                    let message = Message {
                        endpoint,
                        router: &inner,
                        server_info: &self.server_info,
                        headers: &headers,
                        http: false,
                        token: token.clone(),
                        strip_authorization: self.auth.is_some(),
                        peer: None,
                    };
                    match protocol::handle(message, body).await {
                        Reply::Accepted => None,
                        Reply::Json(_, value) => Some(value),
                        Reply::Denied(denied) => Some(
                            json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": denied.message() } }),
                        ),
                    }
                }
            };
            if let Some(reply) = reply {
                out.write_all(format!("{reply}\n").as_bytes())
                    .await
                    .map_err(|e| e.to_string())?;
                out.flush().await.map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub(crate) fn names(&self) -> String {
        let names: Vec<&str> = self.endpoints.iter().map(|e| e.profile.name).collect();
        if names.is_empty() { "none".into() } else { names.join(", ") }
    }

    /// `cargo run -- kervan mcp tools`: every profile and its tools.
    pub(crate) fn describe(&self) -> String {
        let mut out = Vec::new();
        for endpoint in &self.endpoints {
            out.push(format!("POST {}  {}", endpoint.path, endpoint.profile.describe()));
            for tool in &endpoint.tools {
                let scopes = endpoint.scopes_of(tool);
                let scopes =
                    if scopes.is_empty() { String::new() } else { format!("  [scopes: {}]", scopes.join(" ")) };
                out.push(format!("  {}  →  {} {}{scopes}", tool.name, tool.method, tool.path));
            }
            if endpoint.tools.is_empty() {
                out.push("  (no tools)".into());
            }
        }
        if out.is_empty() { "no MCP profiles (Api::mcp_profiles)".into() } else { out.join("\n") }
    }
}

async fn not_allowed() -> Response {
    let mut response = empty(StatusCode::METHOD_NOT_ALLOWED);
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST"));
    response
}

fn empty(status: StatusCode) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    response
}

fn json_response(status: StatusCode, value: &Value) -> Response {
    let mut response = Response::new(Body::from(value.to_string()));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

fn rpc_error(status: StatusCode, code: i64, message: &str) -> Response {
    json_response(status, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": code, "message": message } }))
}
