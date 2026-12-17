# Authentication

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

Sign-in is built from parts. You state each part, Kervan does the security work. Kervan hashes
passwords with argon2id and stores only digests of tokens. It also handles refresh rotation,
CSRF, cookie flags and equal timing for unknown logins. Nothing is derived from names: you name
the table, the columns, the guard and every route.

| Part | What it says |
|---|---|
| `AuthUsers { table, login, password, verified_at }` | the users table and which column is which. `password` holds the argon2id hash, is never sent in any response, and can never be `fillable` (`KERVAN-E076`) |
| `SessionTable { .. }` | the table that keeps sessions, refresh tokens, API keys and one-use mail tokens (digests only) |
| `Store::table(SESSIONS)`, `Store::redis(redis)` (feature `redis`), `Store::memory()` (tests, one process) | where those entries live |
| `Guard::session_cookie(cookie, store)` | an HttpOnly cookie for browsers. Default ttl 14 days |
| `Guard::bearer(store)` | an opaque `Authorization: Bearer` token for mobile apps and SPAs. Default ttl 1 hour |
| `Guard::jwt(JwtKeys::..)` (cargo feature `jwt`; `jwks` for `JwtKeys::jwks(url)`: `kervan = { .., features = ["jwt"] }`) | a signed JWT, checked without a lookup. Default ttl 15 minutes, leeway 30 s |
| `Guard::api_key(header, store)` | keys for scripts, made by a signed-in user. They never expire unless `.ttl(..)` is set |
| `.refresh(Refresh::rotating(ttl))` / `Refresh::reusable(ttl)` (bearer, jwt) | refresh tokens. With `rotating`, each use hands out a new token; a used one that comes back ends the whole sign-in (`auth.refresh_reused`). Add `.in_cookie("refresh")` to keep it in an HttpOnly cookie instead of the body |
| `api.auth("auth", guard)` | the routes, under `/api/auth/..`, one statement each |
| `auth::required("auth")`, `auth::required_any(["auth", "keys"])`, `auth::optional("auth")` | middlewares: they recognize the caller, store `Authenticated`, or answer `401`. The OpenAPI document gets the security scheme and the `401`; for `optional`, no `401` and `{}` among the `security` alternatives (a visitor may call it) |

The golden project's tables and routes:

```rust golden=src/auth.rs#auth_tables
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
```

```rust golden=src/auth.rs#auth_routes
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
```

| Route method | Request | Default path | Answers |
|---|---|---|---|
| `register()` | `POST {login, password, ..fillable}` | `/register` | `201` + the sign-in (signed in at once); `400` `taken` / password rules |
| `login()` | `POST {login, password}` | `/login` | `200` + the sign-in; `401 auth.invalid_credentials`; `403 auth.unverified` with `.require_verified()` |
| `refresh()` | `POST {refresh_token}` (or the cookie) | `/refresh` | `200` new tokens; `401 auth.refresh_invalid` / `auth.refresh_reused` |
| `logout()` | `POST` | `/logout` | `204`, this sign-in ended, cookies cleared |
| `logout_everywhere()` | `POST` | `/logout-all` | `204`, every sign-in of the user ended |
| `me()` | `GET` | `/me` | `200` the user row (`.view(..)` shapes it; never the password) |
| `password_forgot()` | `POST {login}` | `/password/forgot` | always `204`; mails a token through `.send_with(f)` (1 hour) |
| `password_reset()` | `POST {token, password}` | `/password/reset` | `204`, every sign-in ended; `400 auth.token_invalid` |
| `password_change()` | `POST {current_password, password}` (signed in) | `/password/change` | `204`, other sign-ins ended; `400` `current_password` |
| `send_verification_email()` | `POST` (signed in) | `/email/send` | `204`; mails a token through `.send_with(f)` (24 hours) |
| `verify_email()` | `POST {token}` | `/email/verify` | `204`, sets `verified_at` |
| `sessions()` / `end_session()` | `GET` / `DELETE /{id}` | `/sessions` | the user's sign-ins (`current` marks this one) / end one |
| `create_key()` / `keys()` / `delete_key()` (`api_key` guard) | `POST {label}` / `GET` / `DELETE /{id}` | `/keys` | `201` with `key`, shown only this once / the list, without keys / `204` |

- A sign-in's body: `{"token_type": "Bearer", "access_token", "expires_in", "refresh_token"}` for
  bearer and jwt. A session cookie sets `Set-Cookie` and has only `expires_in`. Every sign-in has
  `Cache-Control: no-store`.
- Every route takes `.path("/sign-in")`, `.middleware(..)`, `.rate_limit(RateLimit)` and
  `.with(f)`. `login` also takes `.before_login(hook)`, `.after_login_event(event)` and
  `.require_verified()`. `register` takes `.fillable([..])` (the login column is set by the auth,
  not listed), `.validation(..)`, `.timestamps([..])`, `.before_register(hook)` (a `RegisterCtx`
  with `ctx.form`), `.after_register(hook)` and `.after_register_event(event)`. Routes that take a
  new password take `.password_rules([..])` (default `required(), min(8), max(128)`); the mail
  routes take `.send_with(f)` and `.ttl(..)`.
- Mail: `async fn f(mail: TokenMail) -> TaskResult` runs on its own task after the token is
  stored. `mail.token` is the only copy; put it in a link to your web app, which posts it back.

```rust golden=src/auth.rs#auth_mail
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
```

**Use the caller.** A middleware stores `Authenticated` (`auth`, `user_id`, `session`, `claims`).
A route reads it with `auth::caller(&ctx.req)?`, a hook with
`ctx.req.extension::<Authenticated>()`:

```rust golden=src/auth.rs#whoami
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
```

```rust
posts.insert().middleware(auth::required("auth"));           // 401 without a sign-in
posts.paginate(PAGINATE_DEFAULTS).middleware(auth::optional("auth")); // visitors too; Authenticated when signed in
let caller = ctx.req.extension::<Authenticated>().ok_or_else(|| ApiError::unauthorized("auth.required", "Sign in first."))?;
let user_id = caller.user_id_i64()?;                             // or user_id_str() (a String)
```

**API keys** for scripts, made by a signed-in user (another auth's middleware on the routes):

```rust golden=src/auth.rs#api_keys
/// `/api/keys/..`: API keys in the `X-Api-Key` header. A signed-in user manages their own.
pub fn api_keys(api: &mut Api) {
    let keys = api.auth("keys", Guard::api_key("x-api-key", Store::table(SESSIONS)));
    keys.users(USERS);
    keys.create_key().middleware(auth::required("auth")); // POST   /api/keys/keys
    keys.keys().middleware(auth::required("auth")); //       GET    /api/keys/keys
    keys.delete_key().middleware(auth::required("auth")); // DELETE /api/keys/keys/{id}
}
```

**More recipes** (pick one guard per kind of client; several auths can live side by side):

```rust
// Mobile app or SPA on another domain: opaque bearer tokens, rotating refresh tokens.
let guard = Guard::bearer(Store::table(SESSIONS))
    .ttl(Duration::from_secs(15 * 60))
    .refresh(Refresh::rotating(Duration::from_secs(30 * 24 * 3600)));

// Same, kept in Redis (feature `redis`): every server process sees every sign-in.
let guard = Guard::bearer(Store::redis(redis.clone())).refresh(Refresh::rotating(Duration::from_secs(30 * 24 * 3600)));

// JWT (feature `jwt`): other services verify it without asking the API. A refresh token in a cookie.
let guard = Guard::jwt(JwtKeys::eddsa_pem(&private_pem, &public_pem))     // or JwtKeys::hs256(&secret) (≥ 32 bytes), es256_pem
    .issuer("https://api.example.com")
    .audience("https://api.example.com")
    .claims(role_claim)                                                   // fn(&Record) -> Result<Map<String, Value>, Halt>
    .refresh(Refresh::rotating(Duration::from_secs(7 * 24 * 3600)).in_cookie("refresh"))
    .store(Store::table(SESSIONS))
    .trusted_origins(["https://app.example.com"]);

// Tokens another server issues (feature `jwks`): verify only, no login route.
let guard = Guard::jwt(JwtKeys::jwks("https://auth.example.com/.well-known/jwks.json")).issuer("https://auth.example.com");

// The same keys for MCP clients (mcp.md): the token's `aud` must be the MCP endpoint's URL.
api.mcp_auth(McpAuth::jwt("https://api.example.com", JwtKeys::jwks(JWKS_URL), "https://auth.example.com")
    .authorization_server("https://auth.example.com"));
```

- **CSRF.** A guard that uses cookies refuses a changing request (`POST`, `PUT`, `PATCH`,
  `DELETE`) whose `Origin` is not in `.trusted_origins([..])`, or whose `Sec-Fetch-Site` is
  `cross-site`, with `403 auth.csrf`. A cookie guard without `trusted_origins` is
  `KERVAN-E072`. If something else already protects you, write `.csrf_disabled("why")`.
- **Cookies** are `HttpOnly; Secure; SameSite=Lax; Path=/`. `.cookie_same_site(SameSite::Strict)` and
  `.cookie_domain(..)` change them. `.insecure_cookies("why")` drops `Secure`, only for plain-http
  development. `SameSite::None` without `Secure` is `KERVAN-E072`.
- **Long or missing expiry is allowed.** A JWT without refresh, or a long `.ttl(..)`, is your
  choice. Kervan does not refuse it.
- A JWT cannot be revoked before its `exp`. `logout` ends its refresh token. Keep JWT ttls short.
- `sessions()` and `end_session()` need a store. A session cookie or a bearer token is ended at
  once; a JWT lasts until its `exp`.
- `Store::table` deletes a user's expired entries at each sign-in. Run
  `DELETE FROM auth_sessions WHERE expires_at < now()` from a cron job if many users never sign in
  again.
- `auth::password::hash(..)` / `verify(..)` and `auth::token::generate(..)` / `digest(..)` are
  public, for your own routes (an admin creating a user, say).
- Migration for the tables (golden `migrations/*/0005_auth.sql`): `users.password_hash
  VARCHAR(255)` (nullable: a user without one cannot sign in with a password),
  `users.email_verified_at` (nullable timestamp), and `auth_sessions (id, user_id, kind
  VARCHAR(20), token_hash VARCHAR(64) UNIQUE, family VARCHAR(64), label VARCHAR(100) NULL,
  created_at, expires_at NULL, used_at NULL)` with indexes on `user_id` and `family`. A column of
  the wrong type is `KERVAN-E074`.
