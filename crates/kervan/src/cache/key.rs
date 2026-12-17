use super::CacheScope;
use crate::http::Request;

/// The stored key of a request: `<prefix>:<scope name>:<hash>`, the hash keyed with the store's
/// secret (BLAKE3, 256 bits), so a store never holds the cookies, tokens or addresses a scope
/// reads. `None`: the scope says not to cache this request. The parts in clear are logged only
/// at `RUST_LOG=kervan::cache=trace` (they may hold secrets: never in production).
pub(crate) fn key(prefix: &str, scope: &CacheScope, secret: &[u8; 32], req: &Request) -> Option<String> {
    let plain = plain_key(prefix, scope, req)?;
    let hash = blake3::keyed_hash(secret, plain.as_bytes());
    let stored = format!("{prefix}:{}:{}", scope.name, hash.to_hex());
    tracing::trace!(target: "kervan::cache", key = %stored, parts = %plain);
    Some(stored)
}

/// Prefix, scope name, method, path, raw query string and the scope's values. Every part is
/// written with its length first, so no two different requests share a key.
fn plain_key(prefix: &str, scope: &CacheScope, req: &Request) -> Option<String> {
    let values = scope.values(req)?;
    let mut out = String::from(prefix);
    let mut part = |value: &str| {
        out.push(':');
        out.push_str(&value.len().to_string());
        out.push(':');
        out.push_str(value);
    };
    part(scope.name);
    part(req.method().as_str());
    part(req.path());
    part(req.query_raw());
    for value in &values {
        part(value);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    const NOTHING: CacheScope = CacheScope::new("nothing");
    const USER: CacheScope = CacheScope::new("user")
        .cookie("session")
        .header("authorization");

    fn get(path: &str) -> Request {
        Request::new(Method::GET, path)
    }

    #[test]
    fn only_the_scope_parts_change_the_key() {
        let base = plain_key("p", &NOTHING, &get("/users"));
        assert_ne!(base, plain_key("p", &NOTHING, &get("/users").with_query("page=2")));
        assert_ne!(base, plain_key("q", &NOTHING, &get("/users")));
        assert_ne!(base, plain_key("p", &USER, &get("/users")), "the scope name is in the key");
        assert_eq!(
            base,
            plain_key("p", &NOTHING, &get("/users").with_header("authorization", "Bearer a")),
            "no header unless the scope names it"
        );

        let anonymous = plain_key("p", &USER, &get("/users"));
        let ada = plain_key("p", &USER, &get("/users").with_header("cookie", "theme=dark; session=ada"));
        let bob = plain_key("p", &USER, &get("/users").with_header("cookie", "session=bob"));
        assert_ne!(ada, bob);
        assert_ne!(ada, anonymous);
        assert_eq!(
            ada,
            plain_key("p", &USER, &get("/users").with_header("cookie", "session=ada; other=1")),
            "other cookies do not split the entries"
        );
    }

    #[test]
    fn a_function_part_can_refuse_the_cache() {
        fn tenant(req: &Request) -> Option<String> {
            req.header("x-tenant").map(str::to_string)
        }
        const TENANT: CacheScope = CacheScope::new("tenant").from("x-tenant header", tenant);
        assert_eq!(TENANT.describe(), "tenant (from x-tenant header)", "the name shows in --explain");
        assert_eq!(plain_key("p", &TENANT, &get("/a")), None);
        assert!(plain_key("p", &TENANT, &get("/a").with_header("x-tenant", "3")).is_some());
    }

    #[test]
    fn the_stored_key_shows_no_value() {
        let req = get("/users").with_header("cookie", "session=ada-secret-token");
        let secret = [7u8; 32];
        let stored = key("p", &USER, &secret, &req).unwrap_or_default();
        assert!(stored.starts_with("p:user:"), "{stored}");
        assert_eq!(stored.len(), "p:user:".len() + 64, "{stored}");
        assert!(!stored.contains("ada"), "{stored}");
        assert_ne!(Some(stored), key("p", &USER, &[8u8; 32], &req), "another secret, another key");
    }

    #[test]
    fn parts_cannot_run_into_each_other() {
        let a = get("/a").with_query("b");
        let b = get("/a?b");
        assert_ne!(plain_key("p", &NOTHING, &a), plain_key("p", &NOTHING, &b));
    }
}
