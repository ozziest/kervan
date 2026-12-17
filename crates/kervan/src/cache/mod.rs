//! Response cache for the read endpoints (`paginate`, `list_all`, `show`).
//!
//! ```ignore
//! api.cache_store(MemoryStore::new()).cache_scopes(PER_USER, [EVERYONE]);
//! users.paginate(PAGINATE_DEFAULTS).cache(Cache::ttl(300));                 // PER_USER
//! tags.list_all().cache(Cache::ttl(600).scope(EVERYONE));
//! ```
//!
//! A cached response is kept for `ttl` seconds. The key is the method, path and query string,
//! plus the parts of the request its `CacheScope` names (a cookie, a header, the address, a
//! value a middleware stored): who shares an entry is always written in code. A hit returns the stored response without running the handler: no
//! query, no hooks, no `after_commit_event`. Middlewares still run first, so a rejected request
//! is never answered from the cache.

mod backend;
mod key;
mod scope;
mod store;

use std::time::Duration;

pub use backend::CacheStore;
pub(crate) use key::key;
pub use scope::CacheScope;
pub use store::MemoryStore;

/// The response header that says whether the cache answered: `Hit` or `Missed`.
pub const CACHE_HEADER: &str = "x-kervan-cache";

/// Only a plain 200 is kept; errors and empty answers are not. Nor is a response that sets a
/// cookie: the cookie would go to everyone the entry is served to.
pub(crate) fn storable(response: &crate::http::Response) -> bool {
    response.status == axum::http::StatusCode::OK
        && !response
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
}

#[cfg(test)]
mod tests {
    use crate::http::Response;

    #[test]
    fn a_response_that_sets_a_cookie_is_not_kept() {
        let ok = Response::ok(serde_json::json!({}));
        assert!(super::storable(&ok));
        assert!(!super::storable(&ok.clone().header("Set-Cookie", "session=ada")));
        let missing = Response::text(axum::http::StatusCode::NOT_FOUND, "no");
        assert!(!super::storable(&missing));
    }
}

/// How one read endpoint caches its responses. Start with `Cache::ttl(seconds)`.
#[derive(Debug, Clone)]
pub struct Cache {
    pub(crate) ttl: Duration,
    pub(crate) prefix: &'static str,
    pub(crate) header: bool,
    pub(crate) tagged: bool,
    /// `.scope(..)`; `Api::build()` puts the app's default scope here when it is `None`.
    pub(crate) scope: Option<CacheScope>,
}

impl Cache {
    /// Keeps each response for `seconds` (time-based). `0` is refused at build (`KERVAN-E040`).
    pub fn ttl(seconds: u64) -> Self {
        Self { ttl: Duration::from_secs(seconds), prefix: "kervan-cache", header: true, tagged: false, scope: None }
    }

    /// The key prefix (default `kervan-cache`). Two apps sharing one store keep apart with it.
    pub fn prefix(mut self, prefix: &'static str) -> Self {
        self.prefix = prefix;
        self
    }

    /// Tag-based: the entry is also removed when a `.invalidate_cache()` endpoint writes to a
    /// table the answer was read from (its own, its includes', its parents'). Every endpoint
    /// that writes to such a table must then say what it does with the cache (`KERVAN-E043`).
    pub fn tagged(mut self) -> Self {
        self.tagged = true;
        self
    }

    /// Who shares the entries, when it is not the app's default scope (replaces). The scope must
    /// be one of `Api::cache_scopes(..)` (`KERVAN-E055`).
    pub fn scope(mut self, scope: CacheScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Leaves out the `X-Kervan-Cache: Hit | Missed` response header.
    pub fn without_header(mut self) -> Self {
        self.header = false;
        self
    }

    pub(crate) fn describe(&self) -> String {
        let tagged = if self.tagged { " · tagged" } else { "" };
        let scope = self
            .scope
            .map(|s| format!(" · scope {}", s.describe()))
            .unwrap_or_default();
        format!("ttl {}s{tagged}{scope} · hit → stored response, handler skipped", self.ttl.as_secs())
    }
}
