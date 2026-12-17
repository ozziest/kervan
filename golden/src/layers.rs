//! HTTP layers around the whole app: CORS, security headers, compression, a timeout, an access
//! log and request ids. Each is a ready-made `tower_http` layer; Kervan only takes it with `api.layer(..)`.
//!
//! The order matters: the last `api.layer(..)` sees the request first and the response last.

use std::time::Duration;

use http::{HeaderName, HeaderValue, Method, StatusCode, header};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::app::Api;

// docs:start layers
/// Every layer of the app, in one place. Called from `build` (src/lib.rs). Read it bottom-up: a
/// request meets the last line first, and its response leaves through the first line last.
pub fn http(api: &mut Api) {
    security_headers(api); // headers on every answer
    api.layer(CompressionLayer::new()); // gzip or brotli, as the client's Accept-Encoding asks
    api.layer(TimeoutLayer::with_status_code(StatusCode::SERVICE_UNAVAILABLE, Duration::from_secs(10)));
    api.layer(cors()); // answers preflights before anything below runs
    access_log(api); // one line per request, with its id
    api.layer(PropagateRequestIdLayer::x_request_id()); // copies x-request-id to the response
    api.layer(SetRequestIdLayer::x_request_id(MakeRequestUuid)); // first: an id when none came
}
// docs:end layers

// docs:start cors
/// The web apps that may call this API from a browser. Other origins get no CORS headers, so the
/// browser refuses to hand them the response.
pub const ALLOWED_ORIGINS: [&str; 2] = ["http://localhost:5173", "https://blog.example.com"];

pub fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(ALLOWED_ORIGINS.map(HeaderValue::from_static)))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, header::ACCEPT_LANGUAGE])
        .expose_headers([HeaderName::from_static("x-request-id")])
        .max_age(Duration::from_secs(600)) // the browser caches the preflight answer for 10 minutes
}
// docs:end cors

// docs:start security_headers
/// What `helmet` sets in Node, for a JSON API. `if_not_present` keeps a header the handler set
/// (the docs UI sends its own `content-security-policy`).
pub fn security_headers(api: &mut Api) {
    let set = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
    };
    api.layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff")); // never guess a type from the bytes
    api.layer(set(header::X_FRAME_OPTIONS, "DENY")); // no page may show the API in a frame
    api.layer(set(header::CONTENT_SECURITY_POLICY, "default-src 'none'; frame-ancestors 'none'"));
    api.layer(set(header::REFERRER_POLICY, "no-referrer")); // links out do not carry the URL
    // browsers use HTTPS for a year; only takes effect on a response served over HTTPS
    api.layer(set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000; includeSubDomains"));
}
// docs:end security_headers

// docs:start access_log
/// One `info` line per answered request: method, path, request id, status and time. The query
/// string, headers (`authorization`) and bodies are not logged.
pub fn access_log(api: &mut Api) {
    api.layer(
        TraceLayer::new_for_http()
            .make_span_with(request_span)
            .on_response(DefaultOnResponse::new().level(Level::INFO)),
    );
}

fn request_span<B>(request: &http::Request<B>) -> tracing::Span {
    let id = request
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("-");
    tracing::info_span!("request", method = %request.method(), path = request.uri().path(), id)
}
// docs:end access_log
