use std::sync::Arc;

use super::SecurityScheme;
use crate::context::RequestCtx;
use crate::error::HookResult;
use crate::hooks::{BoxFuture, Hook};

/// A middleware and its documentation in one value. It runs exactly like the function inside;
/// the documentation goes to every operation it is attached to.
///
/// ```ignore
/// pub fn admin() -> DocumentedMiddleware<AppState> {
///     DocumentedMiddleware::new(require_admin)
///         .security(SecurityScheme::bearer("adminToken"))
///         .responds(401, "The admin token is missing or wrong.")
/// }
///
/// posts.delete().middleware(middlewares::admin());
/// ```
pub struct DocumentedMiddleware<S> {
    middleware: Arc<dyn Hook<RequestCtx<S>>>,
    documentation: MiddlewareDocumentation,
}

/// What a `DocumentedMiddleware` adds to an operation.
#[derive(Clone, Debug, Default)]
pub struct MiddlewareDocumentation {
    /// Any one of these is enough (OR). Several documented middlewares on one route all apply
    /// (AND).
    pub(crate) security: Vec<SecurityScheme>,
    /// The schemes may be left out: a caller with no credential goes on (`auth::optional`).
    pub(crate) security_optional: bool,
    pub(crate) responses: Vec<DocumentedResponse>,
}

/// A response the middleware may send instead of the endpoint's: an error body (`code`, `message`, `params`).
#[derive(Clone, Debug)]
pub(crate) struct DocumentedResponse {
    pub status: u16,
    pub description: String,
    /// Response headers: (name, description, schema).
    pub headers: Vec<(String, &'static str, serde_json::Value)>,
}

impl<S: Send + Sync + 'static> DocumentedMiddleware<S> {
    /// Wraps `middleware` (`async fn(ctx: RequestCtx) -> HookResult<RequestCtx>`).
    pub fn new(middleware: impl Hook<RequestCtx<S>>) -> Self {
        Self { middleware: Arc::new(middleware), documentation: MiddlewareDocumentation::default() }
    }

    /// The client authenticates with this scheme. Calling it again adds an alternative.
    pub fn security(mut self, scheme: SecurityScheme) -> Self {
        self.documentation.security.push(scheme);
        self
    }

    /// The middleware may answer with `status` and an error body (appends).
    pub fn responds(mut self, status: u16, description: impl Into<String>) -> Self {
        self.documentation.responses.push(DocumentedResponse {
            status,
            description: description.into(),
            headers: Vec::new(),
        });
        self
    }

    /// The middleware checks a `RateLimit` (default header prefix): `429` with `Retry-After`,
    /// `X-RateLimit-Limit` and `X-RateLimit-Remaining`.
    pub fn rate_limited(self) -> Self {
        self.rate_limited_with_header_prefix("RateLimit")
    }

    /// Like `rate_limited`, for a `RateLimit` with `.header_prefix(prefix)`.
    pub fn rate_limited_with_header_prefix(mut self, prefix: &str) -> Self {
        let prefix = prefix.to_ascii_lowercase();
        self.documentation.responses.push(DocumentedResponse {
            status: 429,
            description: "Too many requests: wait `Retry-After` seconds.".to_string(),
            headers: vec![
                ("retry-after".to_string(), "Seconds until the limit resets.", count()),
                (format!("x-{prefix}-limit"), "Requests allowed per window.", count()),
                (format!("x-{prefix}-remaining"), "Requests left in this window (0 here).", count()),
            ],
        });
        self
    }
}

/// A documented error response (status and description), for middlewares Kervan makes.
pub(crate) fn response(status: u16, description: &str) -> DocumentedResponse {
    DocumentedResponse { status, description: description.to_string(), headers: Vec::new() }
}

fn count() -> serde_json::Value {
    serde_json::json!({ "type": "integer", "minimum": 0 })
}

impl<S: Send + Sync + 'static> Hook<RequestCtx<S>> for DocumentedMiddleware<S> {
    fn call(&self, ctx: RequestCtx<S>) -> BoxFuture<HookResult<RequestCtx<S>>> {
        self.middleware.call(ctx)
    }

    /// The wrapped function's name: `--explain` and `x-kervan-steps` stay the same.
    fn name(&self) -> &'static str {
        self.middleware.name()
    }

    fn documentation(&self) -> Option<&MiddlewareDocumentation> {
        Some(&self.documentation)
    }

    fn auth_binding(&self) -> Option<&crate::auth::middleware::Binding> {
        self.middleware.auth_binding()
    }
}
