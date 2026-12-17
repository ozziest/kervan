//! What a handler reads from every request: its language, the query string, the admin mark.
//! The language middleware also sets Content-Language on every JSON answer of a route.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;

use super::error::{ApiError, NoLanguage};
use super::i18n::{Lang, negotiate};

/// Set by `require_admin` and `notice_admin`.
#[derive(Clone, Copy)]
pub struct Admin;

pub struct Req {
    pub lang: Lang,
    pub admin: bool,
    pub query: Vec<(String, String)>,
    pub headers: HeaderMap,
    pub uri: String,
    pub ip: Option<SocketAddr>,
}

impl Req {
    pub fn query(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Req {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let query = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&parts.uri)
            .map(|q| q.0)
            .unwrap_or_default();
        Ok(Req {
            lang: parts
                .extensions
                .get::<Lang>()
                .copied()
                .unwrap_or(Lang::DEFAULT),
            admin: parts.extensions.get::<Admin>().is_some(),
            query,
            headers: parts.headers.clone(),
            uri: parts.uri.to_string(),
            ip: parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|c| c.0),
        })
    }
}

/// Picks the language; JSON answers say it in Content-Language.
pub async fn language(mut request: Request, next: Next) -> Response {
    let lang = negotiate(
        request
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok()),
    );
    request.extensions_mut().insert(lang);
    let mut response = next.run(request).await;
    let json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if json && response.extensions().get::<NoLanguage>().is_none() {
        response
            .headers_mut()
            .insert(header::CONTENT_LANGUAGE, HeaderValue::from_static(lang.tag()));
    }
    response
}
