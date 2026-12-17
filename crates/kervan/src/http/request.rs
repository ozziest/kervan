use std::collections::HashMap;

use axum::http::{Extensions, HeaderMap, HeaderName, HeaderValue, Method};
use serde_json::Value;

use super::urlencoded;

/// An incoming request, already parsed. Hooks read it through `ctx.req`.
#[derive(Debug, Clone)]
pub struct Request {
    method: Method,
    path: String,
    params: HashMap<String, String>,
    query_raw: String,
    query: Vec<(String, String)>,
    headers: HeaderMap,
    body: Value,
    body_kind: BodyKind,
    language: &'static str,
    client_ip: Option<std::net::IpAddr>,
    client_ip_source: Option<super::ClientIpSource>,
    files: Vec<super::UploadedFile>,
    extensions: Extensions,
}

/// How the body arrived. Form bodies carry only strings; `form::pick` converts them to the
/// column types (`"36"` → `36` for an integer column).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// `application/json` (also no body at all).
    Json,
    /// `application/x-www-form-urlencoded`.
    Form,
    /// `multipart/form-data`: text parts are the body (strings), file parts are `files()`.
    Multipart,
}

impl Request {
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            params: HashMap::new(),
            query_raw: String::new(),
            query: Vec::new(),
            headers: HeaderMap::new(),
            body: Value::Null,
            body_kind: BodyKind::Json,
            language: "en",
            client_ip: None,
            client_ip_source: None,
            files: Vec::new(),
            extensions: Extensions::new(),
        }
    }

    /// An empty `GET /` request, for unit tests of hooks.
    pub fn test() -> Self {
        Self::new(Method::GET, "/")
    }

    pub fn with_params(mut self, params: HashMap<String, String>) -> Self {
        self.params = params;
        self
    }

    pub fn with_query(mut self, raw: impl Into<String>) -> Self {
        self.query_raw = raw.into();
        self.query = urlencoded::pairs_lossy(&self.query_raw);
        self
    }

    pub fn with_headers(mut self, headers: HeaderMap) -> Self {
        self.headers = headers;
        self
    }

    /// Adds one header (for tests). An invalid name or value is not added.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        if let (Ok(name), Ok(value)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(value)) {
            self.headers.append(name, value);
        }
        self
    }

    /// Adds one path parameter (for tests): `with_param("user_id", "7")`.
    pub fn with_param(mut self, name: &str, value: &str) -> Self {
        self.params.insert(name.to_string(), value.to_string());
        self
    }

    pub fn with_body(mut self, body: Value) -> Self {
        self.body = body;
        self.body_kind = BodyKind::Json;
        self
    }

    /// A form body (`application/x-www-form-urlencoded`): an object of string values.
    pub fn with_form_body(mut self, body: serde_json::Map<String, Value>) -> Self {
        self.body = Value::Object(body);
        self.body_kind = BodyKind::Form;
        self
    }

    pub fn method(&self) -> &Method {
        &self.method
    }

    /// The request path, e.g. `/api/users/7`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// A path parameter, e.g. `param("id")` for `/users/{id}`.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }

    /// The raw query string without `?`.
    pub fn query_raw(&self) -> &str {
        &self.query_raw
    }

    /// The first value of a query parameter.
    pub fn query_param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// All query parameter names, in order.
    pub fn query_names(&self) -> impl Iterator<Item = &str> {
        self.query.iter().map(|(k, _)| k.as_str())
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// Every value of a header, in order (a cache scope keys on all of them, so a second
    /// header line cannot hide behind the first). Values that are not text are left out.
    pub(crate) fn header_values(&self, name: &str) -> Vec<&str> {
        self.headers
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect()
    }

    /// Every value of one cookie, across all `Cookie` headers, in order.
    pub(crate) fn cookie_values(&self, name: &str) -> Vec<&str> {
        self.header_values("cookie")
            .into_iter()
            .flat_map(|line| line.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .filter(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .collect()
    }

    /// The token of an `Authorization: Bearer <token>` header.
    pub fn bearer_token(&self) -> Option<&str> {
        self.header("authorization")?
            .strip_prefix("Bearer ")
            .map(str::trim)
    }

    /// The parsed body (`Value::Null` when there is no body). A form body is an object of strings.
    pub fn body(&self) -> &Value {
        &self.body
    }

    pub fn body_kind(&self) -> BodyKind {
        self.body_kind
    }

    /// A multipart body: text parts (as a form body) and files.
    pub fn with_multipart_body(
        mut self,
        fields: serde_json::Map<String, Value>,
        files: Vec<super::UploadedFile>,
    ) -> Self {
        self.body = Value::Object(fields);
        self.body_kind = BodyKind::Multipart;
        self.files = files;
        self
    }

    /// The first uploaded file of form field `name` (multipart bodies only).
    pub fn file(&self, name: &str) -> Option<&super::UploadedFile> {
        self.files.iter().find(|f| f.field == name)
    }

    /// Every uploaded file, in body order.
    pub fn files(&self) -> &[super::UploadedFile] {
        &self.files
    }

    /// The response language, chosen from `Accept-Language` among the app's
    /// `.languages(..)` (`"en"` by default). Sent back as `Content-Language`.
    pub fn language(&self) -> &'static str {
        self.language
    }

    /// The client address, found as `AppConfig::client_ip` says: the TCP peer by default, or
    /// the address a trusted proxy or Cloudflare reports. `None` in in-process tests unless the
    /// `TestClient` was given a peer.
    pub fn client_ip(&self) -> Option<std::net::IpAddr> {
        self.client_ip
    }

    /// Where `client_ip` came from (`tcp`, `x-forwarded-for` or `cf-connecting-ip`).
    pub fn client_ip_source(&self) -> Option<super::ClientIpSource> {
        self.client_ip_source
    }

    /// Sets the client address as the TCP peer's (Kervan does it per request; tests can too).
    pub fn with_client_ip(self, ip: std::net::IpAddr) -> Self {
        self.with_client_ip_from(ip, super::ClientIpSource::Tcp)
    }

    /// Sets the client address and where it came from.
    pub fn with_client_ip_from(mut self, ip: std::net::IpAddr, source: super::ClientIpSource) -> Self {
        self.client_ip = Some(ip);
        self.client_ip_source = Some(source);
        self
    }

    /// Sets the language (Kervan does it per request; tests can too).
    pub fn with_language(mut self, language: &'static str) -> Self {
        self.language = language;
        self
    }

    /// Stores a typed value for later steps of this request (a middleware sets, a hook reads).
    /// One value per type: inserting the same type again replaces it. Use your own small types
    /// (`struct AuthUser { id: i64 }`), not `String` or `i64`, so values cannot collide.
    pub fn insert_extension<T: Clone + Send + Sync + 'static>(&mut self, value: T) {
        self.extensions.insert(value);
    }

    /// The value a middleware stored with `insert_extension`. `None` when no middleware on this
    /// route stored one: handle it (e.g. `ok_or_else(|| ApiError::unauthorized(..))?`).
    pub fn extension<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.extensions.get::<T>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query() {
        let r = Request::test().with_query("page=2&name=a+b&x=%41%zz&flag");
        assert_eq!(r.query_param("page"), Some("2"));
        assert_eq!(r.query_param("name"), Some("a b"));
        assert_eq!(r.query_param("x"), Some("A%zz"));
        assert_eq!(r.query_param("flag"), Some(""));
        assert_eq!(r.query_param("nope"), None);
    }

    #[test]
    fn extensions_are_typed() {
        #[derive(Clone, Debug, PartialEq)]
        struct AuthUser(i64);
        let mut r = Request::test();
        assert_eq!(r.extension::<AuthUser>(), None);
        r.insert_extension(AuthUser(7));
        assert_eq!(r.clone().extension::<AuthUser>(), Some(&AuthUser(7)));
    }
}
