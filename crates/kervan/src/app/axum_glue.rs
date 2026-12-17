//! axum integration: route table → `axum::Router`, axum request → `Request`, `Response` → axum.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body as AxumBody;
use axum::extract::Path;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::routing::{MethodFilter, MethodRouter};

use super::built::Runtime;
use super::route::Route;
use super::wrapper::run_route;
use crate::error::ApiError;
use crate::http::{Body, Request, Response};
use crate::trace;

pub(crate) fn router<S: Send + Sync + 'static>(
    routes: &[Arc<Route<S>>],
    runtime: &Arc<Runtime<S>>,
    mcp: Option<&Arc<crate::mcp::server::Server<S>>>,
) -> axum::Router {
    let inner = inner_router(routes, runtime);
    // MCP tool calls go to the routes alone (no layers around them a second time).
    let mut router = match mcp {
        Some(mcp) => inner.clone().merge(mcp.routes(inner)),
        None => inner,
    };
    if let Some(inspector) = &runtime.inspector {
        router = crate::inspector::wrap(router, inspector);
    }
    // Each call wraps the previous result: the last `Api::layer(..)` sees the request first.
    for layer in &runtime.layers {
        router = layer(router);
    }
    let router = if runtime.config.powered_by_header {
        router.layer(axum::middleware::map_response(powered_by))
    } else {
        router
    };
    let router = match &runtime.health {
        Some((health, prefix)) => router.merge(crate::health::routes(runtime, health, prefix)),
        None => router,
    };
    match &runtime.inspector {
        Some(inspector) => router.merge(crate::inspector::routes(inspector)),
        None => router,
    }
}

/// The routes and the 404/405 answers, without layers or the inspector.
pub(crate) fn inner_router<S: Send + Sync + 'static>(
    routes: &[Arc<Route<S>>],
    runtime: &Arc<Runtime<S>>,
) -> axum::Router {
    // axum wants one MethodRouter per path.
    let mut by_path: Vec<(String, MethodRouter)> = Vec::new();
    for route in routes {
        let Some(filter) = method_filter(&route.method) else {
            tracing::error!(target: "kervan", method = %route.method, "unsupported method; route skipped");
            continue;
        };
        let handler = {
            let (route, runtime) = (Arc::clone(route), Arc::clone(runtime));
            move |params: Option<Path<HashMap<String, String>>>, request: axum::extract::Request| {
                let (route, runtime) = (Arc::clone(&route), Arc::clone(&runtime));
                async move { handle(&route, &runtime, params, request).await }
            }
        };
        match by_path.iter_mut().find(|(path, _)| *path == route.path) {
            Some((_, method_router)) => *method_router = std::mem::take(method_router).on(filter, handler),
            None => by_path.push((route.path.clone(), MethodRouter::new().on(filter, handler))),
        }
    }
    let mut router = axum::Router::new();
    for (path, method_router) in by_path {
        router = router.route(&path, method_router.fallback(method_not_allowed));
    }
    router.fallback(not_found)
}

async fn powered_by(mut response: axum::response::Response) -> axum::response::Response {
    response
        .headers_mut()
        .insert("x-powered-by", HeaderValue::from_static("Kervan"));
    response
}

/// One span per request, named `METHOD /route/{template}` (OpenTelemetry: a server span). The
/// steps of `--explain` are events inside it, the SQL statements child spans.
async fn handle<S: Send + Sync + 'static>(
    route: &Route<S>,
    runtime: &Runtime<S>,
    params: Option<Path<HashMap<String, String>>>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let span = tracing::info_span!(
        target: "kervan",
        "request",
        otel.name = %format_args!("{} {}", route.method, route.path),
        otel.kind = "server",
        http.request.method = %route.method,
        http.route = %route.path,
        http.response.status_code = tracing::field::Empty,
    );
    #[cfg(feature = "otel")]
    {
        let peer = request
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0.ip());
        // A trace started elsewhere continues here only when a proxy the app trusts sent it.
        if runtime.config.client_ip.trusts(peer) {
            crate::otel::continue_trace(&span, request.headers());
        }
    }
    let response = tracing::Instrument::instrument(handle_inner(route, runtime, params, request), span.clone()).await;
    span.record("http.response.status_code", response.status().as_u16());
    response
}

async fn handle_inner<S: Send + Sync + 'static>(
    route: &Route<S>,
    runtime: &Runtime<S>,
    params: Option<Path<HashMap<String, String>>>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let config = &runtime.config;
    let started = std::time::Instant::now();
    crate::inspector::note_route(&route.path);
    let limits =
        crate::http::UploadLimits { max_files: config.upload_max_files, max_file_size: config.upload_max_file_size };
    // Chosen before the body is read, so a body error is in the request language too.
    let language = route.languages.choose(
        request
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok()),
    );
    let response = match to_request(params, request, config, &limits).await {
        Ok(req) => {
            let (response, steps) = trace::record(run_route(route, runtime, req)).await;
            crate::inspector::note_steps(&steps);
            if config.steps_header {
                response.header("x-kervan-steps", serde_json::Value::from(steps).to_string())
            } else {
                response
            }
        }
        Err(error) => super::wrapper::with_language(
            error.into_response(crate::i18n::Render::new(language, runtime.translate.as_ref())),
            &route.languages,
            language,
        ),
    };
    crate::metrics::record_request(
        &route.path,
        route.method.as_str(),
        response.status.as_u16(),
        started.elapsed().as_secs_f64(),
    );
    to_axum(response)
}

async fn to_request(
    params: Option<Path<HashMap<String, String>>>,
    request: axum::extract::Request,
    config: &super::AppConfig,
    limits: &crate::http::UploadLimits,
) -> Result<Request, crate::error::Halt> {
    let (parts, body) = request.into_parts();
    let mcp_call = parts.extensions.get::<crate::mcp::McpCall>().cloned();
    let peer = parts
        .extensions
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip());
    let client = config.client_ip.resolve(peer, &parts.headers);
    let bytes = axum::body::to_bytes(body, config.request_body_limit)
        .await
        .map_err(|_| {
            ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "body.too_large", "The request body is too large.")
        })?;
    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim()
        .to_string();
    let lower = content_type.to_ascii_lowercase();
    crate::inspector::note_body(&bytes, &lower);
    let empty = bytes.iter().all(u8::is_ascii_whitespace);
    let req = Request::new(parts.method, parts.uri.path()).with_query(parts.uri.query().unwrap_or(""));
    let mut req = if empty {
        req.with_body(serde_json::Value::Null)
    } else if lower.starts_with("application/x-www-form-urlencoded") {
        req.with_form_body(crate::http::form_body(&bytes)?)
    } else if lower.starts_with("multipart/form-data") {
        let (fields, files) = crate::http::parse_multipart(bytes, &content_type, limits).await?;
        req.with_multipart_body(fields, files)
    } else {
        req.with_body(
            serde_json::from_slice(&bytes)
                .map_err(|_| ApiError::bad_request("body.not_json", "The request body is not valid JSON."))?,
        )
    }
    .with_headers(parts.headers);
    if let Some((ip, source)) = client {
        req = req.with_client_ip_from(ip, source);
    }
    if let Some(Path(params)) = params {
        req = req.with_params(params);
    }
    if let Some(call) = mcp_call {
        req.insert_extension(call);
    }
    Ok(req)
}

fn to_axum(response: Response) -> axum::response::Response {
    let (content_type, body) = match response.body {
        Body::Json(value) => (Some("application/json"), AxumBody::from(value.to_string())),
        Body::Text(text) => (Some("text/plain; charset=utf-8"), AxumBody::from(text)),
        Body::Html(html) => (Some("text/html; charset=utf-8"), AxumBody::from(html)),
        Body::Empty => (None, AxumBody::empty()),
    };
    let mut out = axum::response::Response::new(body);
    *out.status_mut() = response.status;
    if let Some(content_type) = content_type {
        out.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    }
    for (name, value) in response.headers {
        match (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(&value)) {
            // A handler's own content-type replaces the one its body kind gave.
            (Ok(name), Ok(value)) if name == header::CONTENT_TYPE => {
                out.headers_mut().insert(name, value);
            }
            (Ok(name), Ok(value)) => {
                out.headers_mut().append(name, value);
            }
            _ => tracing::warn!(target: "kervan", header = %name, "invalid response header dropped"),
        }
    }
    out
}

fn method_filter(method: &Method) -> Option<MethodFilter> {
    match *method {
        Method::GET => Some(MethodFilter::GET),
        Method::POST => Some(MethodFilter::POST),
        Method::PUT => Some(MethodFilter::PUT),
        Method::PATCH => Some(MethodFilter::PATCH),
        Method::DELETE => Some(MethodFilter::DELETE),
        _ => None,
    }
}

/// No route matched: English, there is no route to choose a language from.
async fn not_found(method: axum::http::Method) -> axum::response::Response {
    crate::metrics::record_request(crate::metrics::UNMATCHED, method.as_str(), 404, 0.0);
    let error = ApiError::not_found("route.not_found", "Resource not found");
    to_axum(Response::json(StatusCode::NOT_FOUND, error.to_json(crate::i18n::Render::ENGLISH)))
}

async fn method_not_allowed() -> axum::response::Response {
    let error = ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "method.not_allowed", "Method not allowed");
    to_axum(Response::json(StatusCode::METHOD_NOT_ALLOWED, error.to_json(crate::i18n::Render::ENGLISH)))
}
