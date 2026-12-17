use std::future::Future;

use crate::context::RequestCtx;
use crate::error::Halt;
use crate::hooks::BoxFuture;
use crate::http::Response;

/// A custom route handler. Every `async fn(ctx: RequestCtx) -> Result<Response, Halt>` is one;
/// users never implement this trait by hand.
pub trait RouteHandler<S>: Send + Sync + 'static {
    fn call(&self, ctx: RequestCtx<S>) -> BoxFuture<Result<Response, Halt>>;
    /// The function's full path, for `--explain` and logs.
    fn name(&self) -> &'static str;
}

impl<S, F, Fut> RouteHandler<S> for F
where
    S: Send + Sync + 'static,
    F: Fn(RequestCtx<S>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Response, Halt>> + Send + 'static,
{
    fn call(&self, ctx: RequestCtx<S>) -> BoxFuture<Result<Response, Halt>> {
        Box::pin(self(ctx))
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<F>()
    }
}
