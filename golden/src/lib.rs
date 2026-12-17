//! The golden Kervan project: a small blog API (users, posts, tags).
//!
//! `main.rs` and the tests both call [`build`], so tests exercise exactly the served app.

pub mod app;
pub mod auth;
pub mod cache;
pub mod layers;
pub mod mcp;
pub mod middlewares;
pub mod migrate;
pub mod routes;
pub mod schema;
pub mod search;
pub mod services;
pub mod shared;
pub mod tables;
pub mod translations;

use std::sync::Arc;

use kervan::prelude::*;
use kervan::search::SearchEngine;
use kervan::{BuildErrors, BuiltApp};

use app::{Api, AppState};

/// The whole application: every URL it serves starts at a line here (no folder scanning).
// docs:start app
pub fn build(
    config: AppConfig,
    db: Database,
    state: AppState,
    search: Arc<dyn SearchEngine>,
) -> Result<BuiltApp<AppState>, BuildErrors> {
    let mut api = Api::new(config, db, state);
    api.prefix("/api");
    api.languages(["en", "tr"], "en"); // Accept-Language picks one; responses say which
    api.translate(translations::turkish); // Turkish text for error codes (src/translations.rs)
    api.cache_store(MemoryStore::new()) // in this process; `.cache(..)` endpoints keep answers here
        .cache_scopes(cache::PER_CALLER, [cache::PUBLIC]); // who shares an entry (src/cache.rs)
    api.search_engine_shared(search); // `.search(..)` endpoints ask it; `.sync_search(..)` keeps it in step

    auth::sessions(&mut api); // /api/auth/..: sign-in with a session cookie (src/auth.rs)
    auth::api_keys(&mut api); // /api/keys/..: API keys for scripts
    api.actor(auth::load_caller); // who is asking, once per request, for the policies (src/auth.rs)
    tables::users(&mut api); // /api/users
    tables::posts(&mut api); // /api/posts
    tables::user_posts(&mut api); // /api/users/{user_id}/posts
    tables::tags(&mut api); // /api/tags
    tables::post_tags(&mut api); // /api/posts/{post_id}/tags: links between posts and tags
    tables::post_notes(&mut api); // /api/posts/{post_id}/notes: rows of the shared notes table
    routes::health(&mut api); // /api/health
    routes::upload(&mut api); // /api/uploads
    auth::whoami(&mut api); // /api/whoami
    layers::http(&mut api); // CORS, security headers, compression, timeout, request ids (src/layers.rs)
    mcp::endpoints(&mut api); // /api/mcp/reader, /api/mcp/editor: routes as tools for models (src/mcp.rs)

    api.openapi("/openapi.json"); // generated from the endpoint lines; off unless asked
    api.openapi_base(json!({ "info": { "title": "Golden blog API", "version": "0.1.0" } }));
    api.docs_ui("/docs"); // /api/docs: Scalar API reference for the document
    // docs:start inspector
    if cfg!(debug_assertions) {
        api.inspector(Inspector::new()); // /_inspector: every request, its SQL and errors (never in release)
    }
    // docs:end inspector
    api.build()
}
// docs:end app
