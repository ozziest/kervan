//! The layer around the app's routes: opens a collector, runs the request, then builds the
//! entry. It sits inside `Api::layer(..)` layers, so it sees Kervan's own request and response
//! (not compressed, not rewritten).

use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::Response;
use serde_json::Value;

use super::Runtime;
use super::collect::{MAX_BODY, collect};
use super::entry::{Entry, ErrorInfo, Message};
use super::mask::url_pairs;

pub(crate) fn wrap(router: axum::Router, runtime: Arc<Runtime>) -> axum::Router {
    router.layer(axum::middleware::from_fn_with_state(runtime, record))
}

async fn record(State(runtime): State<Arc<Runtime>>, request: Request, next: Next) -> Response {
    let started = Instant::now();
    let at = chrono::Utc::now();
    let mask = &runtime.mask;
    let method = request.method().to_string();
    let path = request.uri().path().to_string();
    let query = request
        .uri()
        .query()
        .map(|q| mask.pairs(url_pairs(q.as_bytes())));
    let request_headers = mask.headers(request.headers());

    let (response, pending) = collect(next.run(request)).await;

    let (parts, body) = response.into_parts();
    // Kervan's bodies are already in memory; a larger one is passed on untouched, not kept.
    let size = axum::body::HttpBody::size_hint(&body).exact();
    let (body, kept) = match size {
        Some(size) if size as usize <= MAX_BODY => match axum::body::to_bytes(body, MAX_BODY).await {
            Ok(bytes) => (Body::from(bytes.clone()), Some(bytes)),
            Err(_) => (Body::empty(), None),
        },
        _ => (body, None),
    };
    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let response_body = match (&kept, size) {
        (Some(bytes), _) => super::capture::body(bytes, content_type, bytes.len(), mask),
        (None, Some(size)) => super::capture::body(&[], content_type, size as usize, mask),
        (None, None) => Value::from("(streamed body, not kept)"),
    };
    let status = parts.status.as_u16();
    let error = error_info(status, &response_body, pending.detail.clone());
    let request_body = match &pending.body {
        Some((bytes, kind, size)) => super::capture::body(bytes, kind, *size, mask),
        None => Value::Null,
    };

    let entry = Entry {
        id: runtime.store.next_id(),
        at,
        method,
        path,
        route: pending.route,
        status,
        took: started.elapsed(),
        request: Message { headers: request_headers, query, body: request_body },
        response: Message { headers: mask.headers(&parts.headers), query: None, body: response_body },
        steps: pending.steps,
        queries: pending.queries,
        queries_dropped: pending.queries_dropped,
        logs: pending.logs,
        logs_dropped: pending.logs_dropped,
        error,
        warnings: Vec::new(),
    };
    let entry = Entry { warnings: super::warnings::of(&entry.queries, runtime.slow_query), ..entry };
    runtime.store.push(Arc::new(entry));
    Response::from_parts(parts, body)
}

/// A response of 400 or more: its `code` and `message` (Kervan's error body), and the detail of
/// an internal error.
fn error_info(status: u16, body: &Value, detail: Option<String>) -> Option<ErrorInfo> {
    if status < 400 && detail.is_none() {
        return None;
    }
    let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
    Some(ErrorInfo { code: text("code"), message: text("message"), detail })
}
