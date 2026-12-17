//! Auth: parts that click together into the sign-in your app needs, with every security detail
//! (hashing, token storage, refresh rotation, CSRF, timing) inside Kervan and tested.
//!
//! ```ignore
//! // src/auth.rs
//! pub const USERS: AuthUsers = AuthUsers {
//!     table: &users::TABLE,
//!     login: users::EMAIL,
//!     password: users::PASSWORD_HASH,
//!     verified_at: None,
//! };
//!
//! pub fn auth(api: &mut Api) {
//!     let guard = Guard::session_cookie("session", Store::table(SESSIONS))
//!         .trusted_origins(["https://app.example.com"]);
//!     let auth = api.auth("auth", guard);       // /api/auth/..
//!     auth.users(USERS);
//!     auth.login();                              // POST /api/auth/login
//!     auth.logout();                             // POST /api/auth/logout
//!     auth.me();                                 // GET  /api/auth/me
//! }
//!
//! // a table file
//! posts.insert().middleware(auth::required("auth"));
//! ```
//!
//! The parts:
//! - [`AuthUsers`]: the users table and which columns mean what.
//! - [`Guard`]: how a signed-in caller is recognized (cookie session, opaque bearer token, JWT,
//!   API key) and how long it lasts; refresh tokens ([`Refresh`]).
//! - [`Store`]: where sessions and tokens are kept (a table, Redis, memory). Only digests.
//! - `api.auth(name, guard)`: the routes, one statement each ([`AuthResource`]).
//! - [`required`], [`required_any`], [`optional`]: middlewares that recognize the caller and
//!   store [`Authenticated`] on the request.
//! - [`password`], [`token`]: the hashing and token functions, for your own routes.

pub(crate) mod checks;
pub mod context;
mod cookie;
mod docs;
mod guard;
#[cfg(feature = "jwks")]
mod jwks;
#[cfg(feature = "jwt")]
mod jwt;
pub(crate) mod middleware;
pub mod password;
mod resource;
mod routes;
mod store;
pub mod token;
mod users;

use std::sync::Arc;

use serde_json::Value;

pub use context::{AuthCtx, RegisterCtx, TokenMail};
pub use cookie::SameSite;
pub use guard::{Authenticated, ClaimsFn, Guard, Refresh};
pub(crate) use guard::{Found, Issued};
#[cfg(feature = "jwt")]
pub use jwt::JwtKeys;

/// The JWT rules of `McpAuth::jwt`: this issuer, no audience here (McpAuth checks it).
#[cfg(feature = "jwt")]
pub(crate) fn jwt_rules(issuer: &str) -> jwt::JwtRules {
    jwt::JwtRules { issuer: Some(issuer.to_string()), audience: None, leeway: 30 }
}

/// A JWT as an MCP token: the claims McpAuth needs.
#[cfg(feature = "jwt")]
pub(crate) async fn verify_for_mcp(
    keys: &JwtKeys,
    rules: &jwt::JwtRules,
    token: &str,
) -> Result<crate::mcp::TokenInfo, crate::mcp::TokenError> {
    use crate::mcp::{TokenError, TokenInfo};
    let claims = jwt::verify(keys, rules, token)
        .await
        .map_err(|refused| match refused {
            jwt::Refused::Unavailable(why) => TokenError::Unavailable(why),
            _ => TokenError::Invalid,
        })?;
    let texts = |value: Option<&Value>| -> Vec<String> {
        match value {
            Some(Value::String(s)) => s.split_whitespace().map(str::to_string).collect(),
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        }
    };
    let subject = claims
        .get("sub")
        .and_then(Value::as_str)
        .ok_or(TokenError::Invalid)?
        .to_string();
    let audience = match claims.get("aud") {
        Some(Value::String(one)) => vec![one.clone()],
        other => texts(other),
    };
    let mut scopes = texts(claims.get("scope"));
    scopes.extend(texts(claims.get("scp")));
    let exp = claims
        .get("exp")
        .and_then(Value::as_i64)
        .ok_or(TokenError::Invalid)?;
    let expires_at = chrono::DateTime::from_timestamp(exp, 0).ok_or(TokenError::Invalid)?;
    Ok(TokenInfo { subject, audience, scopes, expires_at })
}
pub use middleware::{AuthMiddleware, optional, required, required_any};
pub use resource::{
    AuthResource, CreateKeyRoute, DeleteKeyRoute, EndSessionRoute, KeysRoute, LoginRoute, LogoutEverywhereRoute,
    LogoutRoute, MeRoute, PasswordChangeRoute, PasswordForgotRoute, PasswordResetRoute, RefreshRoute, RegisterRoute,
    SendVerificationRoute, SessionsRoute, VerifyEmailRoute,
};
pub use store::{SessionTable, Store};
pub use users::AuthUsers;

use crate::db::Db;
use crate::error::{ApiError, Halt};
use crate::http::Request;
use crate::record::Record;
use crate::route::CustomRoute;
use crate::schema::ColumnType;

/// `401 auth.required`, with `WWW-Authenticate` for the guards that use the header.
pub(crate) fn unauthorized(guard: &Guard) -> ApiError {
    let error = ApiError::unauthorized("auth.required", "Sign in first.");
    match &guard.carrier {
        guard::Carrier::Bearer => error.header("www-authenticate", "Bearer"),
        #[cfg(feature = "jwt")]
        guard::Carrier::Jwt { .. } => error.header("www-authenticate", "Bearer"),
        _ => error,
    }
}

/// What `api.auth(..)` was given, without its routes.
pub(crate) struct AuthParts {
    pub name: &'static str,
    pub guard: Guard,
    pub users: Option<AuthUsers>,
}

/// An auth as requests see it.
pub(crate) struct AuthRuntime {
    pub name: &'static str,
    pub guard: Guard,
    pub users: Option<AuthUsers>,
    /// `{prefix}/{name}`: where the refresh cookie is sent back.
    pub base: String,
}

impl AuthRuntime {
    pub fn users(&self) -> Result<&AuthUsers, Halt> {
        self.users
            .as_ref()
            .ok_or_else(|| Halt::internal("an auth route that needs .users(..) ran without it"))
    }

    /// The caller this auth's guard finds on `req`, with the user id in the users table's type.
    pub async fn recognize(&self, db: &Db, req: &Request) -> Result<Option<Authenticated>, Halt> {
        match self.guard.recognize(db, self.name, req).await? {
            Found::Nothing => Ok(None),
            Found::Caller(mut caller) => {
                if let (Some(users), Value::String(text)) = (&self.users, &caller.user_id)
                    && matches!(users.table.primary_key.ty, ColumnType::Integer | ColumnType::BigInt)
                {
                    caller.user_id = text
                        .parse::<i64>()
                        .map(Value::from)
                        .map_err(|_| -> Halt { unauthorized(&self.guard).into() })?;
                }
                Ok(Some(caller))
            }
        }
    }

    pub async fn issue(
        &self,
        db: &Db,
        user: &Record,
        user_id: &Value,
        family: Option<String>,
        with_refresh: bool,
    ) -> Result<Issued, Halt> {
        self.guard
            .issue(db, self.name, user, user_id, family, &self.base, with_refresh)
            .await
    }

    /// The refresh token of a request: its cookie, or `refresh_token` in the body.
    pub fn refresh_token(&self, req: &Request, refresh: &Refresh) -> Result<Option<String>, Halt> {
        match refresh.cookie {
            Some(name) => Ok(cookie::read(req, name).map(str::to_string)),
            None => match req.body().get("refresh_token") {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => {
                    Err(ApiError::unauthorized("auth.refresh_invalid", "The refresh token is not valid.").into())
                }
            },
        }
    }

    /// `Set-Cookie` values that remove the guard's cookies.
    pub fn clear_cookies(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let guard::Carrier::SessionCookie { name } = &self.guard.carrier {
            out.push(self.guard.cookies.clear(name, "/"));
        }
        if let Some(name) = self.guard.refresh.as_ref().and_then(|r| r.cookie) {
            out.push(self.guard.cookies.clear(name, &self.base));
        }
        out
    }
}

/// The runtimes and the routes (with their paths) of an app's auths.
type Assembled<S> = (Vec<Arc<AuthRuntime>>, Vec<(CustomRoute<S>, String)>);

/// Turns the auths of an app into custom routes and runtimes. Called by `Api::build()`.
pub(crate) fn assemble<S: Send + Sync + 'static>(
    auths: Vec<AuthResource<S>>,
    prefix: &str,
    errors: &mut Vec<crate::error::BuildError>,
) -> Assembled<S> {
    let mut runtimes = Vec::new();
    let mut routes = Vec::new();
    let mut names: Vec<&'static str> = Vec::new();
    for auth in auths {
        let (parts, specs) = auth.into_specs();
        errors.extend(checks::auth(&parts, &specs, &names));
        names.push(parts.name);
        let runtime = Arc::new(AuthRuntime {
            name: parts.name,
            base: format!("{prefix}/{}", parts.name),
            guard: parts.guard,
            users: parts.users,
        });
        for spec in specs {
            let relative = format!("/{}{}", runtime.name, spec.relative_path());
            let mut route = CustomRoute::<S>::new(spec.kind.method(), "/");
            route.middleware.extend(&spec.middleware);
            if spec.kind.writes() {
                route.transaction();
            }
            route.doc(docs::route(&runtime, &spec));
            route.no_mcp();
            route.operation_id = Some(format!("{}.{}", runtime.name, spec.kind.method_name()));
            route.handler = Arc::new(routes::AuthHandler { auth: Arc::clone(&runtime), spec: Arc::new(spec) });
            route.has_handler = true;
            routes.push((route, relative));
        }
        runtimes.push(runtime);
    }
    (runtimes, routes)
}

/// Connects every `auth::required(..)` / `optional(..)` middleware to its auth
/// (`KERVAN-E071` for a name the app does not define).
pub(crate) fn connect<'a>(
    bindings: impl IntoIterator<Item = (String, &'a middleware::Binding)>,
    runtimes: &[Arc<AuthRuntime>],
) -> Vec<crate::error::BuildError> {
    let mut errors = Vec::new();
    for (at, binding) in bindings {
        if let Err(name) = binding.resolve(runtimes) {
            let known: Vec<&str> = runtimes.iter().map(|r| r.name).collect();
            errors.push(crate::error::BuildError::new(
                "KERVAN-E071",
                at,
                format!("the auth middleware names `{name}`, which the app does not define."),
                if known.is_empty() {
                    "add `api.auth(\"<name>\", guard)` (see the guide for agents, llm/auth.md).".to_string()
                } else {
                    format!("use one of: {}.", known.join(", "))
                },
            ));
        }
    }
    errors
}

/// The caller of a context, for hooks: `auth::caller(&ctx.req)?`.
pub fn caller(req: &Request) -> Result<&Authenticated, Halt> {
    Authenticated::from_request(req)
}
