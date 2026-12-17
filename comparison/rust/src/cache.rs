//! Who shares a cached response.

use axum::http::header;

use crate::kit::cache::CacheScope;
use crate::kit::request::Req;

/// One entry per caller and response language: an admin and a visitor never share one.
pub const PER_CALLER: CacheScope = CacheScope {
    name: "per_caller",
    parts: |req: &Req| {
        let auth = req
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        vec![auth.to_string(), req.lang.tag().to_string()]
    },
};

/// One entry per response language for every caller.
pub const PUBLIC: CacheScope = CacheScope { name: "public", parts: |req: &Req| vec![req.lang.tag().to_string()] };
