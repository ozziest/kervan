//! The whole application: every URL it serves starts at a line here.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde_json::json;

use crate::kit::cache::MemoryCache;
use crate::kit::db::Db;
use crate::kit::openapi::{Api, docs_page};
use crate::kit::rate_limit::RateLimit;
use crate::kit::request::language;
use crate::kit::search::SearchEngine;
use crate::services::Mailer;
use crate::{routes, tables};

/// Services shared by every request.
pub struct AppState {
    pub db: Db,
    pub cache: MemoryCache,
    pub search: Arc<dyn SearchEngine>,
    pub mailer: Mailer,
    /// The bearer token `middlewares::require_admin` accepts (env `ADMIN_TOKEN`).
    pub admin_token: String,
    /// Sign-ups per client IP: 20 a minute.
    pub signup_limit: RateLimit,
}

pub type State = axum::extract::State<Arc<AppState>>;

impl AppState {
    pub fn new(db: Db, search: Arc<dyn SearchEngine>, admin_token: String) -> Self {
        let signup_limit = RateLimit::new(20, Duration::from_secs(60));
        Self { db, cache: MemoryCache::default(), search, mailer: Mailer::default(), admin_token, signup_limit }
    }
}

pub fn build(state: AppState) -> Router {
    let mut api = Api::new();
    tables::users(&mut api); // /api/users
    tables::posts(&mut api); // /api/posts
    tables::user_posts(&mut api); // /api/users/{user_id}/posts
    tables::tags(&mut api); // /api/tags
    routes::health(&mut api); // /api/health

    let document = api.document("Golden blog API", "0.1.0");
    let routes = api
        .router
        .route("/openapi.json", get(move || async move { axum::Json(document) }))
        .route("/docs", get(|| async { Html(docs_page("/api/openapi.json")) }))
        .method_not_allowed_fallback(method_not_allowed)
        .route_layer(axum::middleware::from_fn(language));
    Router::new()
        .nest("/api", routes)
        .fallback(not_found)
        .with_state(Arc::new(state))
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "Resource not found" }))).into_response()
}

/// axum sets `Allow`; the body is JSON like every other error.
async fn method_not_allowed() -> Response {
    let mut response =
        (StatusCode::METHOD_NOT_ALLOWED, axum::Json(json!({ "error": "Method not allowed" }))).into_response();
    response
        .extensions_mut()
        .insert(crate::kit::error::NoLanguage);
    response
}
