//! The inspector: records what each request did (request and response, handler steps, SQL,
//! logs, errors) and serves it at `/_inspector`, for development.
//!
//! ```ignore
//! api.inspector(Inspector::new());                       // defaults below
//! api.inspector(
//!     Inspector::new()
//!         .capacity(1000)                                 // entries kept in memory (500)
//!         .mask_fields(["iban"])                          // more masked names
//!         .slow_query(Duration::from_millis(50)),         // the slow query warning (100 ms)
//! );
//! ```
//!
//! - Off unless `Api::inspector` is called. Never in production: a release build, or
//!   `KERVAN_ENV=production`, is a build error (`KERVAN-E061`). There is no way around it.
//! - In memory only: the last `capacity` entries; nothing survives a restart.
//! - Masked: `authorization`, `cookie`, `set-cookie` and every field, query parameter or header
//!   whose name contains password, passwd, secret, token, authorization, cookie, api key,
//!   session, card number or cvv (case and `-`/`_` ignored). SQL is kept with its
//!   placeholders; bound values are never recorded.
//! - Bodies over 64 KB, multipart bodies and binary bodies are described, not kept.
//! - Work moved to another task (`tokio::spawn`, events) is not part of the entry.

mod capture;
pub(crate) mod client;
mod collect;
mod entry;
mod layer;
mod llm;
mod log_layer;
mod mask;
mod panel;
mod routes;
mod store;
mod warnings;

use std::sync::Arc;
use std::time::Duration;

pub(crate) use collect::{note_body, note_detail, note_route, note_steps, watch};
pub use log_layer::{LogLayer, log_layer};

/// Where the inspector is served (not under `Api::prefix`).
pub const PATH: &str = "/_inspector";

/// The inspector's settings. See the module documentation.
#[derive(Debug, Clone)]
pub struct Inspector {
    capacity: usize,
    mask: Vec<String>,
    slow_query: Duration,
}

impl Default for Inspector {
    fn default() -> Self {
        Self::new()
    }
}

impl Inspector {
    /// 500 entries, the default masks, 100 ms for the slow query warning.
    pub fn new() -> Self {
        Self { capacity: 500, mask: Vec::new(), slow_query: Duration::from_millis(100) }
    }

    /// How many entries are kept (at least 1). The oldest goes first.
    pub fn capacity(mut self, entries: usize) -> Self {
        self.capacity = entries.max(1);
        self
    }

    /// More names to mask, on top of the defaults (which cannot be removed). Appends.
    pub fn mask_fields(mut self, names: impl IntoIterator<Item = &'static str>) -> Self {
        self.mask.extend(names.into_iter().map(str::to_string));
        self
    }

    /// A query slower than this gets a warning on its entry.
    pub fn slow_query(mut self, limit: Duration) -> Self {
        self.slow_query = limit;
        self
    }
}

/// What a built app keeps for the inspector.
pub(crate) struct Runtime {
    pub store: store::Store,
    /// `"GET /api/users/{id}"` → its `--explain` text, set once the app is built.
    pub explain: std::sync::OnceLock<std::collections::HashMap<String, String>>,
    pub mask: mask::Mask,
    pub capacity: usize,
    pub slow_query: Duration,
}

impl Runtime {
    pub(crate) fn new(settings: &Inspector) -> Arc<Self> {
        Arc::new(Self {
            store: store::Store::new(settings.capacity),
            explain: std::sync::OnceLock::new(),
            mask: mask::Mask::new(&settings.mask),
            capacity: settings.capacity,
            slow_query: settings.slow_query,
        })
    }
}

/// `router` recorded by the inspector (Kervan's routes, before `Api::layer(..)` layers).
pub(crate) fn wrap(router: axum::Router, runtime: &Arc<Runtime>) -> axum::Router {
    layer::wrap(router, Arc::clone(runtime))
}

/// The inspector's own routes, merged last (outside every layer).
pub(crate) fn routes(runtime: &Arc<Runtime>) -> axum::Router {
    routes::router(Arc::clone(runtime))
}

/// KERVAN-E061 and KERVAN-E062.
pub(crate) fn checks(paths: &[String]) -> Vec<crate::error::BuildError> {
    let env = std::env::var("KERVAN_ENV").ok();
    checks_for(!cfg!(debug_assertions), env.as_deref(), paths)
}

fn checks_for(release: bool, kervan_env: Option<&str>, paths: &[String]) -> Vec<crate::error::BuildError> {
    let mut errors = Vec::new();
    let production = kervan_env.is_some_and(|v| v.trim().eq_ignore_ascii_case("production"));
    if release || production {
        let why = if production { "KERVAN_ENV is production" } else { "this is a release build" };
        errors.push(crate::error::BuildError::new(
            "KERVAN-E061",
            "inspector",
            format!("the inspector is for development only, and {why}."),
            "remove `api.inspector(..)` from production code (for example, call it only in a debug build: `if cfg!(debug_assertions) { .. }`).",
        ));
    }
    for path in paths {
        if path == PATH || path.starts_with(&format!("{PATH}/")) {
            errors.push(crate::error::BuildError::new(
                "KERVAN-E062",
                path.clone(),
                format!("`{PATH}` belongs to the inspector."),
                "move the route to another path.",
            ));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(release: bool, env: Option<&str>, paths: &[&str]) -> Vec<&'static str> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        checks_for(release, env, &paths)
            .iter()
            .map(|e| e.code)
            .collect()
    }

    #[test]
    fn never_in_production() {
        assert!(codes(false, None, &["/api/users"]).is_empty());
        assert!(codes(false, Some("development"), &[]).is_empty());
        assert_eq!(codes(true, None, &[]), ["KERVAN-E061"]);
        assert_eq!(codes(false, Some("Production "), &[]), ["KERVAN-E061"]);
    }

    #[test]
    fn its_path_is_reserved() {
        assert_eq!(
            codes(false, None, &["/_inspector", "/_inspector/x", "/_inspectors"]),
            ["KERVAN-E062", "KERVAN-E062"]
        );
    }
}
