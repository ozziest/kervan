//! `Guard`: how a signed-in caller is recognized on each request, and what a sign-in hands out.
//!
//! | Guard | The client keeps | The server keeps | Ends |
//! |---|---|---|---|
//! | `Guard::session_cookie(name, store)` | an `HttpOnly` cookie | the session (digest) | at once (sign out) |
//! | `Guard::bearer(store)` | an opaque token, `Authorization: Bearer` | the token (digest) | at once |
//! | `Guard::jwt(keys)` (feature `jwt`) | a signed token | nothing (refresh tokens: the store) | when it expires |
//! | `Guard::api_key(header, store)` | a long-lived key in a header | the key (digest) | at once (delete it) |

#[cfg(feature = "jwt")]
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value};

use super::cookie::{CookieSettings, SameSite};
use super::store::{Entry, Kind, Store};
use super::token;
use crate::error::{ApiError, Halt};
use crate::http::Request;
use crate::record::Record;

/// What `.claims(f)` adds to each JWT: `fn(&Record) -> Result<Map<String, Value>, Halt>`, given
/// the user row.
pub type ClaimsFn = dyn Fn(&Record) -> Result<Map<String, Value>, Halt> + Send + Sync;

/// How refresh tokens work for a `bearer` or `jwt` guard.
#[derive(Clone, Debug)]
pub struct Refresh {
    pub(crate) ttl: Duration,
    pub(crate) rotating: bool,
    pub(crate) cookie: Option<&'static str>,
}

impl Refresh {
    /// Each refresh hands out a new refresh token and ends the old one. A refresh token that
    /// comes back after it was used (it was copied) ends the whole sign-in: the thief and the
    /// owner both have to sign in again (`auth.refresh_reused`).
    pub fn rotating(ttl: Duration) -> Self {
        Self { ttl, rotating: true, cookie: None }
    }

    /// The refresh token stays the same until it expires or the user signs out.
    pub fn reusable(ttl: Duration) -> Self {
        Self { ttl, rotating: false, cookie: None }
    }

    /// The refresh token travels in this `HttpOnly` cookie (path: the auth's routes) instead
    /// of the response body, so scripts in a browser never see it. Needs CSRF protection on the
    /// guard (`.trusted_origins(..)`, `KERVAN-E072`).
    pub fn in_cookie(mut self, name: &'static str) -> Self {
        self.cookie = Some(name);
        self
    }
}

#[derive(Clone)]
pub(crate) enum Carrier {
    SessionCookie {
        name: &'static str,
    },
    Bearer,
    #[cfg(feature = "jwt")]
    Jwt {
        keys: super::JwtKeys,
        rules: super::jwt::JwtRules,
        claims: Option<Arc<ClaimsFn>>,
    },
    ApiKey {
        header: &'static str,
        prefix: &'static str,
    },
}

/// How a signed-in caller is recognized. Built once, given to `api.auth(name, guard)`.
///
/// ```ignore
/// let guard = Guard::session_cookie("session", Store::table(SESSIONS))
///     .ttl(Duration::from_secs(14 * 24 * 3600))
///     .trusted_origins(["https://app.example.com"]);
/// ```
#[derive(Clone)]
pub struct Guard {
    pub(crate) carrier: Carrier,
    pub(crate) store: Option<Store>,
    pub(crate) ttl: Option<Duration>,
    pub(crate) refresh: Option<Refresh>,
    pub(crate) cookies: CookieSettings,
    /// `.insecure_cookies(reason)`.
    pub(crate) insecure_reason: Option<&'static str>,
    pub(crate) trusted_origins: Vec<&'static str>,
    /// `.csrf_disabled(reason)`.
    pub(crate) csrf_disabled: Option<&'static str>,
}

impl std::fmt::Debug for Guard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

impl Guard {
    fn with(carrier: Carrier, store: Option<Store>, ttl: Option<Duration>) -> Self {
        Self {
            carrier,
            store,
            ttl,
            refresh: None,
            cookies: CookieSettings::default(),
            insecure_reason: None,
            trusted_origins: Vec::new(),
            csrf_disabled: None,
        }
    }

    /// A session in an `HttpOnly`, `Secure`, `SameSite=Lax` cookie named `name`. For a browser app
    /// on the same site as the API. Default lifetime 14 days (`.ttl(..)`). Needs
    /// `.trusted_origins(..)` or `.csrf_disabled(reason)` (`KERVAN-E072`).
    pub fn session_cookie(name: &'static str, store: Store) -> Self {
        Self::with(Carrier::SessionCookie { name }, Some(store), Some(Duration::from_secs(14 * 24 * 3600)))
    }

    /// An opaque access token in `Authorization: Bearer ..`, looked up in `store` on each
    /// request. Default lifetime 1 hour (`.ttl(..)`); add `.refresh(..)` for longer sign-ins.
    pub fn bearer(store: Store) -> Self {
        Self::with(Carrier::Bearer, Some(store), Some(Duration::from_secs(3600)))
    }

    /// A signed JSON Web Token in `Authorization: Bearer ..` (feature `jwt`). Nothing is looked
    /// up per request; a token stays valid until it expires (default 15 minutes, `.ttl(..)`),
    /// even after sign-out. Refresh tokens (`.refresh(..)`) need `.store(..)`. With keys that
    /// only verify (`JwtKeys::jwks`, `*_public_pem`) the guard accepts another service's tokens
    /// and has no sign-in routes.
    #[cfg(feature = "jwt")]
    pub fn jwt(keys: super::JwtKeys) -> Self {
        Self::with(
            Carrier::Jwt { keys, rules: super::jwt::JwtRules { leeway: 30, ..Default::default() }, claims: None },
            None,
            Some(Duration::from_secs(15 * 60)),
        )
    }

    /// A long-lived key in the request header `header` (e.g. `"x-api-key"`), for programs that
    /// call the API. Keys never expire unless `.ttl(..)` says so; users create and delete them
    /// with the auth's `create_key()` and `delete_key()` routes.
    pub fn api_key(header: &'static str, store: Store) -> Self {
        Self::with(Carrier::ApiKey { header, prefix: "kvk_" }, Some(store), None)
    }

    /// How long what a sign-in hands out lives: the session, the access token or the JWT
    /// (replaces the default). For API keys: how long a new key lives.
    pub fn ttl(mut self, ttl: Duration) -> Self {
        self.ttl = Some(ttl);
        self
    }

    /// Refresh tokens: a sign-in also hands one out, and `refresh()` trades it for a new access
    /// token. `bearer` and `jwt` guards only (`KERVAN-E075`).
    pub fn refresh(mut self, refresh: Refresh) -> Self {
        self.refresh = Some(refresh);
        self
    }

    /// Where a `jwt` guard keeps refresh tokens (required with `.refresh(..)`, `KERVAN-E075`).
    pub fn store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    /// The start of new API keys (default `"kvk_"`), e.g. `"sk_live_"`, so leaked keys are easy to
    /// spot in logs and by secret scanners.
    pub fn key_prefix(mut self, prefix: &'static str) -> Self {
        if let Carrier::ApiKey { prefix: p, .. } = &mut self.carrier {
            *p = prefix;
        }
        self
    }

    /// `SameSite` of the guard's cookies (default `Lax`).
    pub fn cookie_same_site(mut self, same_site: SameSite) -> Self {
        self.cookies.same_site = same_site;
        self
    }

    /// `Domain` of the guard's cookies (default: none, the API's host only).
    pub fn cookie_domain(mut self, domain: &'static str) -> Self {
        self.cookies.domain = Some(domain);
        self
    }

    /// Cookies without `Secure`, so they travel over plain HTTP. Browsers already send `Secure`
    /// cookies to `http://localhost`; this is for other plain-HTTP setups. The reason is required
    /// (`KERVAN-E070`).
    pub fn insecure_cookies(mut self, reason: &'static str) -> Self {
        self.cookies.secure = false;
        self.insecure_reason = Some(reason);
        self
    }

    /// The browser origins allowed to send changing requests (`POST`, `PUT`, `PATCH`,
    /// `DELETE`) with the guard's cookies, e.g. `["https://app.example.com"]`. A request from any
    /// other origin is `403 auth.csrf`. Requests without `Origin` and `Sec-Fetch-Site` (programs,
    /// not browsers) pass.
    pub fn trusted_origins(mut self, origins: impl IntoIterator<Item = &'static str>) -> Self {
        self.trusted_origins = origins.into_iter().collect();
        self
    }

    /// No CSRF check on the guard's cookies, with the reason (e.g. "the API only accepts JSON
    /// bodies and CORS allows no other site").
    pub fn csrf_disabled(mut self, reason: &'static str) -> Self {
        self.csrf_disabled = Some(reason);
        self
    }

    /// The `iss` claim: written into new tokens and required in every token.
    #[cfg(feature = "jwt")]
    pub fn issuer(mut self, issuer: impl Into<String>) -> Self {
        if let Carrier::Jwt { rules, .. } = &mut self.carrier {
            rules.issuer = Some(issuer.into());
        }
        self
    }

    /// The `aud` claim: written into new tokens and required in every token.
    #[cfg(feature = "jwt")]
    pub fn audience(mut self, audience: impl Into<String>) -> Self {
        if let Carrier::Jwt { rules, .. } = &mut self.carrier {
            rules.audience = Some(audience.into());
        }
        self
    }

    /// Clock difference allowed on `exp` and `nbf`, in seconds (default 30).
    #[cfg(feature = "jwt")]
    pub fn leeway(mut self, seconds: u64) -> Self {
        if let Carrier::Jwt { rules, .. } = &mut self.carrier {
            rules.leeway = seconds;
        }
        self
    }

    /// Extra claims for each new JWT, from the user row: `fn(&Record) -> Result<Map, Halt>`.
    /// The reserved ones (`sub`, `exp`, `iat`, `nbf`, `iss`, `aud`, `sid`) are Kervan's; setting
    /// one is a 500.
    #[cfg(feature = "jwt")]
    pub fn claims<F>(mut self, f: F) -> Self
    where
        F: Fn(&Record) -> Result<Map<String, Value>, Halt> + Send + Sync + 'static,
    {
        if let Carrier::Jwt { claims, .. } = &mut self.carrier {
            *claims = Some(Arc::new(f));
        }
        self
    }

    pub(crate) fn describe(&self) -> String {
        let carrier = match &self.carrier {
            Carrier::SessionCookie { name } => format!("session cookie `{name}`"),
            Carrier::Bearer => "opaque bearer token".to_string(),
            #[cfg(feature = "jwt")]
            Carrier::Jwt { keys, .. } => format!("JWT ({})", keys.describe()),
            Carrier::ApiKey { header, .. } => format!("API key in `{header}`"),
        };
        let mut out = carrier;
        if let Some(ttl) = self.ttl {
            out.push_str(&format!(", ttl {}s", ttl.as_secs()));
        }
        if let Some(refresh) = &self.refresh {
            out.push_str(&format!(
                ", {} refresh {}s{}",
                if refresh.rotating { "rotating" } else { "reusable" },
                refresh.ttl.as_secs(),
                refresh
                    .cookie
                    .map(|c| format!(" in cookie `{c}`"))
                    .unwrap_or_default()
            ));
        }
        if let Some(store) = &self.store {
            out.push_str(&format!(", store {}", store.describe()));
        }
        out
    }

    /// The cookie names this guard reads, if any.
    pub(crate) fn uses_cookies(&self) -> bool {
        matches!(self.carrier, Carrier::SessionCookie { .. })
            || self.refresh.as_ref().is_some_and(|r| r.cookie.is_some())
    }

    pub(crate) fn is_api_key(&self) -> bool {
        matches!(self.carrier, Carrier::ApiKey { .. })
    }

    /// True when a sign-in can hand something out (JWT keys that cannot sign cannot).
    pub(crate) fn can_issue(&self) -> bool {
        match &self.carrier {
            #[cfg(feature = "jwt")]
            Carrier::Jwt { keys, .. } => keys.can_sign(),
            Carrier::ApiKey { .. } => false,
            _ => true,
        }
    }

    pub(crate) fn kind(&self) -> Kind {
        match &self.carrier {
            Carrier::SessionCookie { .. } => Kind::Session,
            Carrier::ApiKey { .. } => Kind::ApiKey,
            _ => Kind::Access,
        }
    }

    /// The OpenAPI scheme of the credential a request carries.
    pub(crate) fn security_scheme(&self, name: &'static str) -> crate::documentation::SecurityScheme {
        use crate::documentation::SecurityScheme;
        match &self.carrier {
            Carrier::SessionCookie { name: cookie } => SecurityScheme::api_key_cookie(name, cookie),
            Carrier::Bearer => SecurityScheme::bearer(name),
            #[cfg(feature = "jwt")]
            Carrier::Jwt { .. } => SecurityScheme::custom(
                name,
                serde_json::json!({ "type": "http", "scheme": "bearer", "bearerFormat": "JWT" }),
            ),
            Carrier::ApiKey { header, .. } => SecurityScheme::api_key_header(name, header),
        }
    }

    pub(crate) fn store_ref(&self) -> Result<&Store, Halt> {
        self.store
            .as_ref()
            .ok_or_else(|| Halt::internal("this guard has no store (Api::build should have refused it)"))
    }

    /// `403 auth.csrf` for a changing request from an origin the guard does not trust.
    pub(crate) fn check_origin(&self, req: &Request) -> Result<(), Halt> {
        if self.csrf_disabled.is_some() || !changes(req) {
            return Ok(());
        }
        let refused = || -> Halt {
            ApiError::forbidden("auth.csrf", "The request came from a site this API does not trust.").into()
        };
        if let Some(origin) = req.header("origin") {
            return if self.trusted_origins.contains(&origin) { Ok(()) } else { Err(refused()) };
        }
        match req.header("sec-fetch-site") {
            None | Some("same-origin") | Some("none") => Ok(()),
            Some(_) => Err(refused()),
        }
    }
}

fn changes(req: &Request) -> bool {
    use axum::http::Method;
    !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS)
}

/// Who a request belongs to. An `auth::required(..)` or `auth::optional(..)` middleware stores
/// it; hooks read it with `ctx.req.extension::<Authenticated>()`.
#[derive(Clone, Debug, PartialEq)]
pub struct Authenticated {
    /// The name of the auth that recognized the caller (`api.auth(name, ..)`).
    pub auth: &'static str,
    /// The user's primary key. A JWT's `sub` is text: `"7"` for user 7 of a numeric table,
    /// unless the auth has `.users(..)`, which turns it back into the column's type.
    pub user_id: Value,
    /// The sign-in (a session, an access token's family, an API key's id). `None` for a JWT
    /// without `sid` (one another service issued).
    pub session: Option<String>,
    /// A JWT's claims; `None` for the other guards.
    pub claims: Option<Map<String, Value>>,
}

impl Authenticated {
    /// The user id as a number (500 when it is not one: the code asked for the wrong type).
    pub fn user_id_i64(&self) -> Result<i64, Halt> {
        match &self.user_id {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
        .ok_or_else(|| Halt::internal("the signed-in user's id is not a number"))
    }

    /// The user id as text.
    pub fn user_id_str(&self) -> String {
        super::store::id_text(&self.user_id)
    }

    /// The caller from a request, or `401 auth.required`. For hooks on routes whose
    /// middleware may let anonymous callers through (`auth::optional`).
    pub fn from_request(req: &Request) -> Result<&Authenticated, Halt> {
        req.extension::<Authenticated>()
            .ok_or_else(|| ApiError::unauthorized("auth.required", "Sign in first.").into())
    }
}

/// What a sign-in hands out: JSON fields for the body, and cookies.
#[derive(Debug, Default)]
pub(crate) struct Issued {
    pub body: Map<String, Value>,
    pub cookies: Vec<String>,
}

/// What a guard found on a request.
pub(crate) enum Found {
    /// No credential of this guard at all.
    Nothing,
    Caller(Authenticated),
}

impl Guard {
    /// Hands out what a sign-in gets: a session cookie, an access token (and a refresh token).
    /// `refresh_path` is where the refresh cookie is sent back (the auth's routes).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn issue(
        &self,
        db: &crate::db::Db,
        auth: &'static str,
        user: &Record,
        user_id: &Value,
        family: Option<String>,
        refresh_path: &str,
        with_refresh: bool,
    ) -> Result<Issued, Halt> {
        let family = match family {
            Some(f) => f,
            None => token::random_id()?,
        };
        let mut issued = Issued::default();
        if let Some(table) = self.store.as_ref().and_then(Store::session_table) {
            table.prune_user(db, user_id).await?;
        }
        match &self.carrier {
            Carrier::SessionCookie { name } => {
                let raw = token::generate("kvs_")?;
                let entry = Entry::new(Kind::Session, token::digest(&raw), user_id.clone(), family.clone(), self.ttl);
                self.store_ref()?.insert(db, &entry).await?;
                issued
                    .cookies
                    .push(self.cookies.set(name, &raw, "/", self.ttl));
            }
            Carrier::Bearer => {
                let raw = token::generate("kva_")?;
                let entry = Entry::new(Kind::Access, token::digest(&raw), user_id.clone(), family.clone(), self.ttl);
                self.store_ref()?.insert(db, &entry).await?;
                issued.body.insert("token_type".into(), "Bearer".into());
                issued.body.insert("access_token".into(), raw.into());
            }
            #[cfg(feature = "jwt")]
            Carrier::Jwt { keys, rules, claims } => {
                let now = chrono::Utc::now().timestamp();
                let ttl = self.ttl.unwrap_or(Duration::from_secs(900)).as_secs() as i64;
                let mut map = match claims {
                    Some(f) => f(user)?,
                    None => Map::new(),
                };
                if let Some(reserved) = super::jwt::RESERVED.iter().find(|k| map.contains_key(**k)) {
                    return Err(Halt::internal(format!("the auth's .claims(..) set the reserved claim `{reserved}`")));
                }
                map.insert("sub".into(), super::store::id_text(user_id).into());
                map.insert("iat".into(), now.into());
                map.insert("exp".into(), (now + ttl).into());
                map.insert("sid".into(), family.clone().into());
                if let Some(issuer) = &rules.issuer {
                    map.insert("iss".into(), issuer.clone().into());
                }
                if let Some(audience) = &rules.audience {
                    map.insert("aud".into(), audience.clone().into());
                }
                issued.body.insert("token_type".into(), "Bearer".into());
                issued
                    .body
                    .insert("access_token".into(), super::jwt::sign(keys, &map)?.into());
            }
            Carrier::ApiKey { .. } => {
                return Err(Halt::internal("an API key guard has no sign-in (Api::build should have refused it)"));
            }
        }
        let _ = (auth, user);
        if let Some(ttl) = self.ttl {
            issued
                .body
                .insert("expires_in".into(), ttl.as_secs().into());
        }
        if let Some(refresh) = self.refresh.as_ref().filter(|_| with_refresh) {
            let raw = token::generate("kvr_")?;
            let entry =
                Entry::new(Kind::Refresh, token::digest(&raw), user_id.clone(), family.clone(), Some(refresh.ttl));
            self.store_ref()?.insert(db, &entry).await?;
            match refresh.cookie {
                Some(name) => issued.cookies.push(
                    self.cookies
                        .set(name, &raw, refresh_path, Some(refresh.ttl)),
                ),
                None => {
                    issued.body.insert("refresh_token".into(), raw.into());
                }
            }
            issued
                .body
                .insert("refresh_expires_in".into(), refresh.ttl.as_secs().into());
        }
        Ok(issued)
    }

    /// The credential of this guard on `req`, checked. A credential that is there but wrong is
    /// `401` (it never falls back to anonymous).
    pub(crate) async fn recognize(&self, db: &crate::db::Db, auth: &'static str, req: &Request) -> Result<Found, Halt> {
        let unauthorized = || -> Halt { super::unauthorized(self).into() };
        match &self.carrier {
            Carrier::SessionCookie { name } => {
                let Some(raw) = super::cookie::read(req, name) else { return Ok(Found::Nothing) };
                self.check_origin(req)?;
                self.lookup(db, auth, Kind::Session, raw)
                    .await?
                    .ok_or_else(unauthorized)
                    .map(Found::Caller)
            }
            Carrier::Bearer => {
                let Some(raw) = req.bearer_token() else { return Ok(Found::Nothing) };
                self.lookup(db, auth, Kind::Access, raw)
                    .await?
                    .ok_or_else(unauthorized)
                    .map(Found::Caller)
            }
            Carrier::ApiKey { header, .. } => {
                let Some(raw) = req.header(header).map(str::trim).filter(|v| !v.is_empty()) else {
                    return Ok(Found::Nothing);
                };
                self.lookup(db, auth, Kind::ApiKey, raw)
                    .await?
                    .ok_or_else(unauthorized)
                    .map(Found::Caller)
            }
            #[cfg(feature = "jwt")]
            Carrier::Jwt { keys, rules, .. } => {
                let Some(raw) = req.bearer_token() else { return Ok(Found::Nothing) };
                match super::jwt::verify(keys, rules, raw).await {
                    Ok(claims) => {
                        let user_id = claims.get("sub").cloned().unwrap_or(Value::Null);
                        let session = claims
                            .get("sid")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        Ok(Found::Caller(Authenticated { auth, user_id, session, claims: Some(claims) }))
                    }
                    Err(super::jwt::Refused::Expired) => {
                        Err(ApiError::unauthorized("auth.expired", "The access token has expired.")
                            .header("www-authenticate", r#"Bearer error="invalid_token""#)
                            .into())
                    }
                    Err(super::jwt::Refused::Invalid) => Err(unauthorized()),
                    Err(super::jwt::Refused::Unavailable(detail)) => {
                        tracing::warn!(target: "kervan", auth, %detail, "JWT keys unavailable");
                        Err(ApiError::new(
                            axum::http::StatusCode::SERVICE_UNAVAILABLE,
                            "auth.unavailable",
                            "Sign-in cannot be checked right now.",
                        )
                        .into())
                    }
                }
            }
        }
    }

    async fn lookup(
        &self,
        db: &crate::db::Db,
        auth: &'static str,
        kind: Kind,
        raw: &str,
    ) -> Result<Option<Authenticated>, Halt> {
        if !token::plausible(raw) {
            return Ok(None);
        }
        let entry = self
            .store_ref()?
            .find(db, kind, &token::digest(raw))
            .await?;
        Ok(entry.map(|e| Authenticated { auth, user_id: e.user_id, session: Some(e.family), claims: None }))
    }
}
