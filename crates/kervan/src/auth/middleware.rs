//! `auth::required(..)`, `auth::required_any(..)`, `auth::optional(..)`: middlewares that
//! recognize the caller with the guards of named auths.
//!
//! They name an auth (`api.auth("auth", ..)`) instead of holding its guard, so table files need
//! nothing but the name; `Api::build()` connects each one to its auth and refuses a name the app
//! does not define (`KERVAN-E071`).

use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};

use super::{AuthRuntime, Authenticated};
use crate::context::RequestCtx;
use crate::documentation::MiddlewareDocumentation;
use crate::error::{Halt, HookResult};
use crate::hooks::{BoxFuture, Hook};

/// What a middleware asks for, connected to the auths at build.
#[doc(hidden)]
pub struct Binding {
    pub(crate) names: Vec<&'static str>,
    pub(crate) optional: bool,
    pub(crate) resolved: OnceLock<Resolved>,
}

#[doc(hidden)]
pub struct Resolved {
    pub(crate) auths: Vec<Arc<AuthRuntime>>,
    pub(crate) documentation: MiddlewareDocumentation,
}

impl Binding {
    /// Connects the binding to the app's auths. `Err(name)` for a name the app does not define.
    pub(crate) fn resolve(&self, auths: &[Arc<AuthRuntime>]) -> Result<(), &'static str> {
        if self.resolved.get().is_some() {
            return Ok(());
        }
        let mut found = Vec::new();
        for name in &self.names {
            let auth = auths.iter().find(|a| a.name == *name).ok_or(*name)?;
            found.push(Arc::clone(auth));
        }
        let mut documentation = MiddlewareDocumentation::default();
        for auth in &found {
            documentation
                .security
                .push(auth.guard.security_scheme(auth.name));
        }
        documentation.security_optional = self.optional;
        if !self.optional {
            documentation
                .responses
                .push(crate::documentation::middleware::response(
                    401,
                    "No valid sign-in (`auth.required`, `auth.expired`).",
                ));
        }
        if found
            .iter()
            .any(|a| a.guard.uses_cookies() && a.guard.csrf_disabled.is_none())
        {
            documentation
                .responses
                .push(crate::documentation::middleware::response(
                    403,
                    "From a site the API does not trust (`auth.csrf`).",
                ));
        }
        let _ = self.resolved.set(Resolved { auths: found, documentation });
        Ok(())
    }
}

/// A middleware made by `auth::required(..)` and friends.
pub struct AuthMiddleware<S> {
    binding: Arc<Binding>,
    _state: PhantomData<fn() -> S>,
}

impl<S> Clone for AuthMiddleware<S> {
    fn clone(&self) -> Self {
        Self { binding: Arc::clone(&self.binding), _state: PhantomData }
    }
}

fn middleware<S>(names: Vec<&'static str>, optional: bool) -> AuthMiddleware<S> {
    AuthMiddleware { binding: Arc::new(Binding { names, optional, resolved: OnceLock::new() }), _state: PhantomData }
}

/// The caller must be signed in with the auth `name`, else `401 auth.required`. Stores
/// `Authenticated` on the request.
///
/// ```ignore
/// posts.insert().middleware(auth::required("auth"));
/// ```
pub fn required<S>(name: &'static str) -> AuthMiddleware<S> {
    middleware(vec![name], false)
}

/// Like `required`, with any of these auths, tried in order (e.g. a browser session or an API
/// key: `auth::required_any(["web", "keys"])`). A credential that is present but wrong is `401`
/// at once; the next auth is tried only when the request has none for this one.
pub fn required_any<S>(names: impl IntoIterator<Item = &'static str>) -> AuthMiddleware<S> {
    middleware(names.into_iter().collect(), false)
}

/// Stores `Authenticated` when the caller is signed in with `name`, and lets anonymous callers
/// through. A credential that is present but wrong is still `401`.
pub fn optional<S>(name: &'static str) -> AuthMiddleware<S> {
    middleware(vec![name], true)
}

/// The caller of `ctx` per the auths of a resolved binding.
pub(crate) async fn recognize(
    auths: &[Arc<AuthRuntime>],
    db: &crate::db::Db,
    req: &crate::http::Request,
) -> Result<Option<Authenticated>, Halt> {
    for auth in auths {
        if let Some(caller) = auth.recognize(db, req).await? {
            return Ok(Some(caller));
        }
    }
    Ok(None)
}

impl<S: Send + Sync + 'static> Hook<RequestCtx<S>> for AuthMiddleware<S> {
    fn call(&self, mut ctx: RequestCtx<S>) -> BoxFuture<HookResult<RequestCtx<S>>> {
        let binding = Arc::clone(&self.binding);
        Box::pin(async move {
            let resolved = binding
                .resolved
                .get()
                .ok_or_else(|| Halt::internal("an auth middleware ran on an app that Api::build did not connect"))?;
            match recognize(&resolved.auths, &ctx.db, &ctx.req).await? {
                Some(caller) => {
                    ctx.req.insert_extension(caller);
                    Ok(ctx)
                }
                None if binding.optional => Ok(ctx),
                None => {
                    let first = resolved
                        .auths
                        .first()
                        .ok_or_else(|| Halt::internal("an auth middleware names no auth"))?;
                    Err(super::unauthorized(&first.guard).into())
                }
            }
        })
    }

    fn name(&self) -> &'static str {
        match (self.binding.optional, self.binding.names.len()) {
            (true, _) => "kervan::auth::optional",
            (false, 1) => "kervan::auth::required",
            _ => "kervan::auth::required_any",
        }
    }

    fn documentation(&self) -> Option<&MiddlewareDocumentation> {
        self.binding.resolved.get().map(|r| &r.documentation)
    }

    fn auth_binding(&self) -> Option<&Binding> {
        Some(&self.binding)
    }
}
