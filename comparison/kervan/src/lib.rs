//! The golden Kervan project: a small blog API (users, posts, tags).
//!
//! `main.rs` and the tests both call [`build`], so tests exercise exactly the served app.

pub mod app;
pub mod cache;
pub mod middlewares;
pub mod migrate;
pub mod routes;
pub mod schema;
pub mod search;
pub mod services;
pub mod shared;
pub mod tables;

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
    api.languages(["en", "tr"], "en"); // Accept-Language: tr → Turkish validation messages
    api.cache_store(MemoryStore::new()) // in this process; `.cache(..)` endpoints keep answers here
        .cache_scopes(cache::PER_CALLER, [cache::PUBLIC]); // who shares an entry (src/cache.rs)
    api.search_engine_shared(search); // `.search(..)` endpoints ask it; `.sync_search(..)` keeps it in step

    tables::users(&mut api); // /api/users
    tables::posts(&mut api); // /api/posts
    tables::user_posts(&mut api); // /api/users/{user_id}/posts
    tables::tags(&mut api); // /api/tags
    routes::health(&mut api); // /api/health

    api.openapi("/openapi.json"); // generated from the endpoint lines; off unless asked
    api.openapi_base(json!({ "info": { "title": "Golden blog API", "version": "0.1.0" } }));
    api.docs_ui("/docs"); // /api/docs: Scalar API reference for the document
    api.build()
}
// docs:end app
