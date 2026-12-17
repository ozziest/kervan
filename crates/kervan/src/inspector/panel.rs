//! The panel at `/_inspector`: one page, one script, two stylesheets and two fonts, all built
//! into the crate. It uses the docs site's look: `css/tokens.css` is a copy of
//! `website/theme/assets/css/tokens.css` and the fonts are the site's Geist files (OFL, see
//! `fonts/OFL-Geist.txt`). No CDN and no inline script: the policy lets the page load only its
//! own files and talk only to this server. The script writes entry values as text, never as HTML.

use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};

pub(crate) struct File {
    body: &'static [u8],
    content_type: &'static str,
}

const fn text(body: &'static str, content_type: &'static str) -> File {
    File { body: body.as_bytes(), content_type }
}

/// `(path under /_inspector, file)`.
pub(crate) const FILES: &[(&str, File)] = &[
    ("", text(include_str!("panel/index.html"), "text/html; charset=utf-8")),
    ("/favicon.svg", text(include_str!("panel/favicon.svg"), "image/svg+xml")),
    ("/panel.js", text(include_str!("panel/panel.js"), "text/javascript; charset=utf-8")),
    ("/css/tokens.css", text(include_str!("panel/css/tokens.css"), "text/css; charset=utf-8")),
    ("/css/panel.css", text(include_str!("panel/css/panel.css"), "text/css; charset=utf-8")),
    (
        "/fonts/Geist-Variable.woff2",
        File { body: include_bytes!("panel/fonts/Geist-Variable.woff2"), content_type: "font/woff2" },
    ),
    (
        "/fonts/GeistMono-Variable.woff2",
        File { body: include_bytes!("panel/fonts/GeistMono-Variable.woff2"), content_type: "font/woff2" },
    ),
];

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; \
                      connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; \
                      frame-ancestors 'none'";

pub(crate) fn respond(file: &'static File) -> Response {
    let mut response = file.body.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(file.content_type));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(POLICY));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    response
}
