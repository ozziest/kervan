//! Sign-in: which table holds the users, how a signed-in caller is recognized, and the routes.
//! Every route is one line; everything security-sensitive (hashing, token storage, CSRF,
//! timing) is Kervan's.
//!
//! - `auth`: browser sessions in an HttpOnly cookie, kept in `auth_sessions`.
//! - `keys`: API keys for scripts, created by a signed-in user.
//!
//! Other endpoints ask for a signed-in caller with `.middleware(auth::required("auth"))`.

use std::time::Duration;

use kervan::auth::{self, AuthUsers, Authenticated, Guard, SessionTable, Store};
use kervan::prelude::*;
use kervan::rate_limit::RateLimit;
use kervan::rules::{max, required};

use crate::app::{ActorCtx, Api, AuthCtx, RequestCtx, TokenMail};
use crate::middlewares;
use crate::schema::{auth_sessions, users};
use crate::shared::public_user;

// docs:start auth_tables
/// The users table and which column is which. `password` is never sent in a response and can
/// never be `fillable` (KERVAN-E076): only the auth's routes set it.
pub const USERS: AuthUsers = AuthUsers {
    table: &users::TABLE,
    login: users::EMAIL,
    password: users::PASSWORD_HASH,
    verified_at: Some(users::EMAIL_VERIFIED_AT),
};

/// Where sessions, API keys and one-use mail tokens are kept (only their digests).
pub const SESSIONS: SessionTable = SessionTable {
    table: &auth_sessions::TABLE,
    user_id: auth_sessions::USER_ID,
    kind: auth_sessions::KIND,
    token_hash: auth_sessions::TOKEN_HASH,
    family: auth_sessions::FAMILY,
    label: auth_sessions::LABEL,
    created_at: auth_sessions::CREATED_AT,
    expires_at: auth_sessions::EXPIRES_AT,
    used_at: auth_sessions::USED_AT,
};
// docs:end auth_tables

// docs:start actor
/// Who is asking, as this app sees them: built once per request by `load_caller`
/// (`api.actor(..)` in `lib.rs`). Policies read it as `ctx.actor()`, hooks as
/// `ctx.req.actor::<Caller>()`.
#[derive(Debug, Clone)]
pub struct Caller {
    /// The signed-in user (`auth::optional("auth")` on the route); `None` for the admin token alone.
    pub user_id: Option<Value>,
    /// The request carries the server's admin token.
    pub admin: bool,
}

/// `Ok(None)`: a visitor (no session, no admin token).
pub async fn load_caller(ctx: ActorCtx) -> ActorResult<Caller> {
    let admin = middlewares::has_admin_token(&ctx.req, &ctx.state);
    let user_id = ctx
        .req
        .extension::<Authenticated>()
        .map(|me| me.user_id.clone());
    if !admin && user_id.is_none() {
        return Ok(None);
    }
    Ok(Some(Caller { user_id, admin }))
}
// docs:end actor

/// The web app's origin: changing requests that carry the session cookie must come from it.
const WEB_APP: &str = "http://localhost:5173";

// docs:start auth_routes
/// `/api/auth/..`: a session cookie for the web app.
pub fn sessions(api: &mut Api) {
    let guard = Guard::session_cookie("session", Store::table(SESSIONS))
        .ttl(Duration::from_secs(14 * 24 * 3600))
        .trusted_origins([WEB_APP]);
    let auth = api.auth("auth", guard);
    auth.users(USERS);

    auth.register() //                                   POST /api/auth/register
        .fillable([users::NAME])
        .validation(Rules::new().field(users::NAME, [required(), max(50)]))
        .timestamps([users::CREATED_AT, users::UPDATED_AT])
        .after_register_event(welcome);
    auth.login() //                                      POST /api/auth/login
        .rate_limit(RateLimit::new("login", 10, Duration::from_secs(60)));
    auth.logout(); //                                    POST /api/auth/logout
    auth.logout_everywhere(); //                         POST /api/auth/logout-all
    auth.me().view(public_user()); //                    GET  /api/auth/me
    auth.password_forgot().send_with(mail_link); //      POST /api/auth/password/forgot
    auth.password_reset(); //                            POST /api/auth/password/reset
    auth.password_change(); //                           POST /api/auth/password/change
    auth.send_verification_email().send_with(mail_link); // POST /api/auth/email/send
    auth.verify_email(); //                              POST /api/auth/email/verify
    auth.sessions(); //                                  GET  /api/auth/sessions
    auth.end_session(); //                               DELETE /api/auth/sessions/{id}
}
// docs:end auth_routes

// docs:start api_keys
/// `/api/keys/..`: API keys in the `X-Api-Key` header. A signed-in user manages their own.
pub fn api_keys(api: &mut Api) {
    let keys = api.auth("keys", Guard::api_key("x-api-key", Store::table(SESSIONS)));
    keys.users(USERS);
    keys.create_key().middleware(auth::required("auth")); // POST   /api/keys/keys
    keys.keys().middleware(auth::required("auth")); //       GET    /api/keys/keys
    keys.delete_key().middleware(auth::required("auth")); // DELETE /api/keys/keys/{id}
}
// docs:end api_keys

// docs:start whoami
/// `GET /api/whoami`: a route for a browser session or an API key alike.
pub fn whoami(api: &mut Api) {
    api.route(route::get("/whoami"))
        .middleware(auth::required_any(["auth", "keys"]))
        .handler(who);
}

/// The middleware stored the caller; a route reads it with `auth::caller(&ctx.req)`.
async fn who(ctx: RequestCtx) -> Result<Response, Halt> {
    let caller: &Authenticated = auth::caller(&ctx.req)?;
    Ok(Response::ok(json!({ "user_id": caller.user_id, "auth": caller.auth })))
}
// docs:end whoami

// docs:start auth_mail
/// Sends a password reset or email verification link. Runs on its own task, after the token is
/// stored; `mail.token` is the only copy of the token, never stored or logged.
async fn mail_link(mail: TokenMail) -> TaskResult {
    let email = mail
        .user
        .opt_str(users::EMAIL)?
        .unwrap_or_default()
        .to_string();
    mail.state.mailer.send_link(&email, &mail.token).await
}

/// After a sign-up is committed.
async fn welcome(ctx: AuthCtx) -> TaskResult {
    let email = ctx
        .user
        .opt_str(users::EMAIL)?
        .unwrap_or_default()
        .to_string();
    ctx.state.mailer.send_welcome(&email).await
}
// docs:end auth_mail
