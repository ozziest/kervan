use std::sync::Arc;

use serde_json::Value;

use super::RouteHandler;
use crate::context::RequestCtx;
use crate::error::Halt;
use crate::hooks::BoxFuture;
use crate::http::Response;

/// A handler that always answers with the same JSON (the OpenAPI document, the route list).
pub(crate) struct StaticJson {
    pub name: &'static str,
    pub body: Arc<Value>,
}

impl<S: Send + Sync + 'static> RouteHandler<S> for StaticJson {
    fn call(&self, _ctx: RequestCtx<S>) -> BoxFuture<Result<Response, Halt>> {
        let body = Arc::clone(&self.body);
        Box::pin(async move { Ok(Response::ok((*body).clone())) })
    }

    fn name(&self) -> &'static str {
        self.name
    }
}
