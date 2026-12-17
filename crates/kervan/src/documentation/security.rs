use serde_json::{Value, json};

/// How a client authenticates, as an OpenAPI security scheme. `name` is the scheme's name in
/// `components/securitySchemes`; one name must always mean the same scheme (`KERVAN-E032`).
///
/// ```
/// use kervan::documentation::SecurityScheme;
/// let admin = SecurityScheme::bearer("adminToken").description("The ADMIN_TOKEN value.");
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SecurityScheme {
    pub(crate) name: &'static str,
    pub(crate) definition: Value,
}

impl SecurityScheme {
    /// `Authorization: Bearer <token>`.
    pub fn bearer(name: &'static str) -> Self {
        Self { name, definition: json!({ "type": "http", "scheme": "bearer" }) }
    }

    /// `Authorization: Basic <base64(user:password)>`.
    pub fn basic(name: &'static str) -> Self {
        Self { name, definition: json!({ "type": "http", "scheme": "basic" }) }
    }

    /// A key in a request header: `api_key_header("apiKey", "X-Api-Key")`.
    pub fn api_key_header(name: &'static str, header: &'static str) -> Self {
        Self { name, definition: json!({ "type": "apiKey", "in": "header", "name": header }) }
    }

    /// A key in a query parameter.
    pub fn api_key_query(name: &'static str, parameter: &'static str) -> Self {
        Self { name, definition: json!({ "type": "apiKey", "in": "query", "name": parameter }) }
    }

    /// A key in a cookie.
    pub fn api_key_cookie(name: &'static str, cookie: &'static str) -> Self {
        Self { name, definition: json!({ "type": "apiKey", "in": "cookie", "name": cookie }) }
    }

    /// Any other scheme (OAuth 2, OpenID Connect), written as its OpenAPI object.
    pub fn custom(name: &'static str, definition: Value) -> Self {
        Self { name, definition }
    }

    /// A sentence for readers of the document.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.definition["description"] = Value::from(text.into());
        self
    }

    pub fn name(&self) -> &'static str {
        self.name
    }
}
