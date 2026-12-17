//! Who shares a cached response. A scope names the parts of the request that go into the cache
//! key; nothing else does (only the method, path and query string are always there). Registered
//! once in `build`: `PER_CALLER` is the default, `PUBLIC` is picked with `.scope(PUBLIC)`.

use kervan::prelude::*;

// docs:start cache_scopes
/// The default: one entry per caller and response language. An admin's token and a visitor
/// without one never share an entry.
pub const PER_CALLER: CacheScope = CacheScope::new("per_caller")
    .header("authorization")
    .from("language", response_language);

/// One entry per response language for every caller: for answers that do not depend on who
/// asks.
pub const PUBLIC: CacheScope = CacheScope::new("public").from("language", response_language);

/// The language Kervan picked from `Accept-Language` (`en` or `tr`), not the raw header: the
/// many ways to write the header would split the entries.
fn response_language(req: &Request) -> Option<String> {
    Some(req.language().to_string())
}
// docs:end cache_scopes
