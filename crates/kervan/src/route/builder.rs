use std::sync::Arc;

use axum::http::Method;

use super::RouteHandler;
use crate::context::RequestCtx;
use crate::error::Halt;
use crate::hooks::{BoxFuture, Hook, Slot};
use crate::http::Response;

/// A custom route: method, path, wrapper settings and the handler. Made by `route::get(..)` and
/// friends, published with `api.route(..)` or `users.route(..)`, finished with `.handler(f)`:
///
/// ```ignore
/// api.route(route::get("/health")).handler(health);
/// ```
///
/// A route without `.handler(..)` is a startup error (`KERVAN-E035`).
pub struct CustomRoute<S> {
    pub(crate) method: Method,
    pub(crate) path: &'static str,
    pub(crate) transaction: bool,
    pub(crate) middleware: Slot<RequestCtx<S>>,
    pub(crate) handler: Arc<dyn RouteHandler<S>>,
    pub(crate) has_handler: bool,
    /// `.doc(..)`: the OpenAPI operation. `None`: listed as `Custom endpoint (<handler>)`.
    pub(crate) doc: Option<crate::documentation::RouteDocument>,
    /// `.mcp(..)` / `.no_mcp()`.
    pub(crate) mcp: crate::mcp::McpSetting,
    /// The OpenAPI operation id of routes Kervan makes (`auth.login`); others are numbered.
    pub(crate) operation_id: Option<String>,
}

/// Stands in until `.handler(..)` is called; `build()` refuses a route that still has it.
struct MissingHandler;

impl<S: Send + Sync + 'static> RouteHandler<S> for MissingHandler {
    fn call(&self, _ctx: RequestCtx<S>) -> BoxFuture<Result<Response, Halt>> {
        Box::pin(async { Err(Halt::internal("custom route without a handler")) })
    }

    fn name(&self) -> &'static str {
        "(no handler)"
    }
}

impl<S: Send + Sync + 'static> CustomRoute<S> {
    pub(crate) fn new(method: Method, path: &'static str) -> Self {
        Self::with_handler(method, path, Arc::new(MissingHandler), false)
    }

    fn with_handler(method: Method, path: &'static str, handler: Arc<dyn RouteHandler<S>>, has: bool) -> Self {
        Self {
            method,
            path,
            transaction: false,
            middleware: Slot::new("middleware"),
            handler,
            has_handler: has,
            doc: None,
            mcp: crate::mcp::McpSetting::Unset,
            operation_id: None,
        }
    }

    /// Same middleware shape as on endpoints; runs after the resource's (if any). Appends.
    pub fn middleware(&mut self, middleware: impl Hook<RequestCtx<S>>) -> &mut Self {
        self.middleware.push_hook(middleware);
        self
    }

    /// Runs the handler in one transaction (`ctx.db`): committed when the response status is
    /// < 400, rolled back otherwise.
    pub fn transaction(&mut self) -> &mut Self {
        self.transaction = true;
        self
    }

    /// `async fn(ctx: RequestCtx) -> Result<Response, Halt>` (replaces).
    pub fn handler(&mut self, handler: impl RouteHandler<S>) -> &mut Self {
        self.handler = Arc::new(handler);
        self.has_handler = true;
        self
    }

    /// Offers this route as an MCP tool (replaces), as on endpoints. Its arguments come from
    /// `.doc(..)`; without it the tool takes the path parameters and, unless it is a `GET` or
    /// `DELETE`, any JSON `body`.
    pub fn mcp(&mut self, tool: impl Into<crate::mcp::McpTool>) -> &mut Self {
        self.mcp = crate::mcp::McpSetting::Tool(tool.into());
        self
    }

    /// Never an MCP tool (replaces `.mcp(..)`).
    pub fn no_mcp(&mut self) -> &mut Self {
        self.mcp = crate::mcp::McpSetting::Off;
        self
    }

    /// Runs `f` on this route: `.with(admin_only)`.
    pub fn with(&mut self, f: impl FnOnce(&mut Self)) -> &mut Self {
        f(self);
        self
    }

    /// A `GET path` route answered by Kervan with `handler`, behind `middleware` (metrics).
    pub(crate) fn kervan_guarded(
        path: &'static str,
        handler: Arc<dyn RouteHandler<S>>,
        middleware: Slot<RequestCtx<S>>,
    ) -> Self {
        let mut route = Self::with_handler(Method::GET, path, handler, true);
        route.middleware = middleware;
        route.mcp = crate::mcp::McpSetting::Off;
        route
    }

    /// A `GET path` route answered by Kervan itself (OpenAPI, route list).
    pub(crate) fn kervan_json(path: &'static str, name: &'static str, body: serde_json::Value) -> Self {
        Self::with_handler(Method::GET, path, Arc::new(super::StaticJson { name, body: Arc::new(body) }), true)
    }

    /// A `GET path` route answering with a fixed HTML page (the docs UI).
    pub(crate) fn kervan_html(
        path: &'static str,
        name: &'static str,
        html: String,
        headers: Vec<(&'static str, String)>,
    ) -> Self {
        let page = super::StaticPage { name, html: Arc::new(html), headers: Arc::new(headers) };
        Self::with_handler(Method::GET, path, Arc::new(page), true)
    }
}

impl<S: 'static> CustomRoute<S> {
    pub fn handler_name(&self) -> &'static str {
        self.handler.name()
    }

    /// Documents the route in the OpenAPI document (replaces).
    pub fn doc(&mut self, document: crate::documentation::RouteDocument) -> &mut Self {
        self.doc = Some(document);
        self
    }
}
