use std::future::Future;

use super::BoxFuture;
use crate::error::HookResult;

/// Something that can run at a hook slot. Every `async fn(ctx: C) -> HookResult<C>` is one;
/// users never implement this trait by hand.
pub trait Hook<C>: Send + Sync + 'static {
    fn call(&self, ctx: C) -> BoxFuture<HookResult<C>>;
    /// The function's full path (e.g. `my_api::v1::hooks::users::hash_password`), for
    /// `--explain` and logs. Closures show up as `{{closure}}`; prefer named functions.
    fn name(&self) -> &'static str;
    /// What a `DocumentedMiddleware` adds to the OpenAPI document; `None` for plain functions.
    fn documentation(&self) -> Option<&crate::documentation::MiddlewareDocumentation> {
        None
    }
    /// `auth::required(..)` and friends: the auths they name, connected by `Api::build()`.
    #[doc(hidden)]
    fn auth_binding(&self) -> Option<&crate::auth::middleware::Binding> {
        None
    }
}

impl<C, F, Fut> Hook<C> for F
where
    C: Send + 'static,
    F: Fn(C) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HookResult<C>> + Send + 'static,
{
    fn call(&self, ctx: C) -> BoxFuture<HookResult<C>> {
        Box::pin(self(ctx))
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<F>()
    }
}
