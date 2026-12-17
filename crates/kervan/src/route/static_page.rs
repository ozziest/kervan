use std::sync::Arc;

use axum::http::StatusCode;

use super::RouteHandler;
use crate::context::RequestCtx;
use crate::error::Halt;
use crate::hooks::BoxFuture;
use crate::http::Response;

/// A handler that always answers with the same HTML and headers (the docs page).
pub(crate) struct StaticPage {
    pub name: &'static str,
    pub html: Arc<String>,
    pub headers: Arc<Vec<(&'static str, String)>>,
}

impl<S: Send + Sync + 'static> RouteHandler<S> for StaticPage {
    fn call(&self, _ctx: RequestCtx<S>) -> BoxFuture<Result<Response, Halt>> {
        let html = Arc::clone(&self.html);
        let headers = Arc::clone(&self.headers);
        Box::pin(async move {
            let mut response = Response::html(StatusCode::OK, (*html).clone());
            for (name, value) in headers.iter() {
                response = response.header(*name, value.clone());
            }
            Ok(response)
        })
    }

    fn name(&self) -> &'static str {
        self.name
    }
}
