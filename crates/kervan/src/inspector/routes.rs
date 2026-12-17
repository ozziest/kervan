//! The inspector's own routes under `/_inspector`. They are added outside every `Api::layer(..)`
//! (a permissive CORS layer must not open them to other sites) and are not recorded.
//!
//! A browser request sent by another site (`Sec-Fetch-Site: cross-site` or `same-site`) is
//! refused, so a page you visit cannot read or clear the entries.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};

use super::store::Filter;
use super::{PATH, Runtime};

pub(crate) fn router(runtime: Arc<Runtime>) -> axum::Router {
    let api = axum::Router::new()
        .route(&format!("{PATH}/entries"), get(list).delete(clear))
        .route(&format!("{PATH}/entries/{{id}}"), get(show))
        .route(&format!("{PATH}/stream"), get(stream))
        .layer(axum::middleware::from_fn(guard))
        .with_state(runtime);
    // The page and its files: fixed bytes, readable from anywhere (a link may open the page).
    let mut router = api;
    for (path, file) in super::panel::FILES {
        router = router.route(&format!("{PATH}{path}"), get(move || async move { super::panel::respond(file) }));
    }
    router
}

async fn guard(request: Request, next: Next) -> Response {
    let site = request
        .headers()
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("none");
    if !matches!(site, "same-origin" | "none") {
        return error(StatusCode::FORBIDDEN, "inspector.cross_site", "The inspector only answers its own pages.");
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    response
}

fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, axum::Json(json!({ "code": code, "message": message }))).into_response()
}

/// `?status=2xx|3xx|4xx|5xx &errors=1 &warned=1 &path=text &before=id &limit=n` (default 50).
pub(crate) fn filter(params: &HashMap<String, String>, capacity: usize) -> Result<Filter, String> {
    let flag = |name: &str| matches!(params.get(name).map(String::as_str), Some("1" | "true"));
    let number = |name: &str| -> Result<Option<u64>, String> {
        params
            .get(name)
            .map(|v| {
                v.parse()
                    .map_err(|_| format!("`{name}` must be a whole number"))
            })
            .transpose()
    };
    let status_class = match params.get("status").map(String::as_str) {
        None | Some("") => None,
        Some(s @ ("1xx" | "2xx" | "3xx" | "4xx" | "5xx")) => Some(u16::from(s.as_bytes()[0] - b'0')),
        Some(_) => return Err("`status` is one of 1xx, 2xx, 3xx, 4xx, 5xx".into()),
    };
    let limit = number("limit")?
        .map_or(50, |n| n as usize)
        .clamp(1, capacity);
    Ok(Filter {
        status_class,
        errors: flag("errors"),
        warned: flag("warned"),
        path: params.get("path").filter(|p| !p.is_empty()).cloned(),
        before: number("before")?,
        limit,
    })
}

async fn list(State(runtime): State<Arc<Runtime>>, Query(params): Query<HashMap<String, String>>) -> Response {
    match filter(&params, runtime.capacity) {
        Ok(filter) => {
            let entries: Vec<Value> = runtime
                .store
                .list(&filter)
                .iter()
                .map(|e| e.summary())
                .collect();
            axum::Json(json!({ "entries": entries })).into_response()
        }
        Err(message) => error(StatusCode::BAD_REQUEST, "inspector.bad_filter", &message),
    }
}

/// `?format=llm`: the entry as plain text (`inspector::llm`).
async fn show(
    State(runtime): State<Arc<Runtime>>,
    Path(id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    match id.parse().ok().and_then(|id| runtime.store.get(id)) {
        Some(entry) if params.get("format").map(String::as_str) == Some("llm") => {
            let key = entry
                .route
                .as_ref()
                .map(|r| format!("{} {r}", entry.method));
            let explain = key.and_then(|k| runtime.explain.get().and_then(|m| m.get(&k)).cloned());
            let text = super::llm::text(&entry, explain.as_deref());
            ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response()
        }
        Some(entry) => axum::Json(entry.full()).into_response(),
        None => error(StatusCode::NOT_FOUND, "inspector.not_found", "No such entry (it may have been pushed out)."),
    }
}

async fn clear(State(runtime): State<Arc<Runtime>>) -> StatusCode {
    runtime.store.clear();
    StatusCode::NO_CONTENT
}

/// Server-sent events: one `entry` event (the summary) per new request.
async fn stream(State(runtime): State<Arc<Runtime>>) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use tokio::sync::broadcast::error::RecvError;

    let events = futures::stream::unfold(runtime.store.subscribe(), |mut live| async move {
        loop {
            match live.recv().await {
                Ok(entry) => {
                    let event = Event::default()
                        .event("entry")
                        .data(entry.summary().to_string());
                    return Some((Ok::<_, std::convert::Infallible>(event), live));
                }
                // Missed entries: the panel reloads the list on the next one anyway.
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response()
}
