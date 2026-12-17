//! Middlewares: `async fn(ctx: RequestCtx) -> HookResult<RequestCtx>`, attached with
//! `resource.middleware(..)` or `<endpoint>.middleware(..)`. They run before the transaction.
//!
//! Kervan cannot see what a middleware checks, so each one is attached as a
//! `DocumentedMiddleware`: the function plus what it means for clients. The OpenAPI document
//! of every endpoint it guards says so.

use kervan::prelude::*;

use crate::app::{AppState, RequestCtx};

// ---- who may call an endpoint ----------------------------------------------------------------

// docs:start admin_documented
/// Admin-only endpoints: the bearer token, or 401.
pub fn admin() -> DocumentedMiddleware<AppState> {
    DocumentedMiddleware::new(require_admin)
        .security(SecurityScheme::bearer("adminToken").description("The server's ADMIN_TOKEN."))
        .responds(401, "The admin token is missing or wrong.")
}
// docs:end admin_documented

// docs:start require_admin
/// Who passed `require_admin`. Hooks read it with `ctx.req.extension::<Admin>()`.
#[derive(Clone)]
pub struct Admin;

/// `Authorization: Bearer <ADMIN_TOKEN>` or `401`.
pub async fn require_admin(mut ctx: RequestCtx) -> HookResult<RequestCtx> {
    if !is_admin(&ctx) {
        return Err(ApiError::unauthorized("auth.required", "Unauthorized").into());
    }
    ctx.req.insert_extension(Admin);
    Ok(ctx)
}
// docs:end require_admin

// docs:start notice_admin
/// Refuses no one: with the admin token the request carries `Admin`, without it the request goes
/// on as a visitor. The posts scope reads the mark (`tables::posts::visible_posts`), so the posts
/// resources and `GET /users/{id}` use it. It guards nothing, so it is a plain function and adds nothing to the OpenAPI document.
pub async fn notice_admin(mut ctx: RequestCtx) -> HookResult<RequestCtx> {
    if is_admin(&ctx) {
        ctx.req.insert_extension(Admin);
    }
    Ok(ctx)
}
// docs:end notice_admin

fn is_admin(ctx: &RequestCtx) -> bool {
    has_admin_token(&ctx.req, &ctx.state)
}

/// The request's bearer token is the admin token. An empty admin token never matches, so a
/// request without a token is never an admin. Also read by the actor (`auth::load_caller`).
pub fn has_admin_token(req: &Request, state: &AppState) -> bool {
    let token = req.bearer_token().unwrap_or_default();
    !state.admin_token.is_empty() && constant_time_eq(token.as_bytes(), state.admin_token.as_bytes())
}

/// Compares without stopping at the first different byte, so the response time does not tell
/// an attacker how much of a guessed token was right.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

// ---- rate limits ----------------------------------------------------------------------------

// docs:start signup_limit
/// Sign-ups: 429 after too many from one client IP in a minute.
pub fn signup_limit() -> DocumentedMiddleware<AppState> {
    DocumentedMiddleware::new(limit_signups).rate_limited()
}

/// 429 after too many sign-ups from one client IP in a minute (see `AppState::signup_limit`).
pub async fn limit_signups(ctx: RequestCtx) -> HookResult<RequestCtx> {
    ctx.state.signup_limit.check(&ctx.req).await?;
    Ok(ctx)
}
// docs:end signup_limit

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kervan::prelude::*;
    use kervan::{EndpointInfo, EndpointKind};

    use super::{Admin, constant_time_eq, notice_admin, require_admin};
    use crate::app::{AppState, RequestCtx};
    use crate::schema::users;
    use crate::services::Mailer;

    fn ctx(authorization: Option<&str>) -> RequestCtx {
        let state = AppState::new(Arc::new(Mailer::new()), "secret".into(), std::env::temp_dir());
        let mut ctx = RequestCtx::test(state, Some(EndpointInfo::test(&users::TABLE, EndpointKind::Delete)));
        if let Some(value) = authorization {
            ctx.req = Request::test().with_header("authorization", value);
        }
        ctx
    }

    #[tokio::test]
    async fn require_admin_checks_the_token() {
        let ok = require_admin(ctx(Some("Bearer secret"))).await;
        assert!(ok.is_ok_and(|ctx| ctx.req.extension::<Admin>().is_some()));
        assert!(require_admin(ctx(Some("Bearer wrong"))).await.is_err());
        assert!(require_admin(ctx(None)).await.is_err());
    }

    #[tokio::test]
    async fn notice_admin_refuses_no_one() {
        let admin = notice_admin(ctx(Some("Bearer secret"))).await;
        assert!(admin.is_ok_and(|ctx| ctx.req.extension::<Admin>().is_some()));
        let visitor = notice_admin(ctx(Some("Bearer wrong"))).await;
        assert!(visitor.is_ok_and(|ctx| ctx.req.extension::<Admin>().is_none()));
    }

    #[tokio::test]
    async fn an_empty_admin_token_matches_nothing() {
        let state = AppState::new(Arc::new(Mailer::new()), String::new(), std::env::temp_dir());
        let ctx = RequestCtx::test(state, Some(EndpointInfo::test(&users::TABLE, EndpointKind::Delete)));
        assert!(require_admin(ctx).await.is_err());
    }

    #[test]
    fn compares_tokens() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret!"));
        assert!(!constant_time_eq(b"", b"secret"));
    }
}
