+++
title = "Authentication"
description = "Sign-in from parts you state: the users table, a guard, a store and one line per route. Hashing, token storage, refresh rotation and CSRF are Kervan's."
+++

Kervan gives you the sign-in parts, and you put them together. Each part is one line you write:
which table holds the users, how a signed-in caller is recognized, where sessions live, which
routes exist. Nothing is guessed from names. The security work inside the parts is done and
tested by Kervan:

- Passwords are hashed with argon2id, with the OWASP-recommended settings. Old hashes are
  upgraded the next time the user signs in.
- An unknown login and a wrong password get the same answer after the same amount of work, so
  the response time does not tell an attacker which emails exist.
- Tokens are 256 random bits. Only their digests are stored, so a copy of the database signs no
  one in.
- With rotating refresh tokens, each use hands out a new token. A used one that comes back
  means it was copied, and the whole sign-in ends.
- Cookies are `HttpOnly`, `Secure` and `SameSite=Lax`. A cookie request from a site you did not
  list is refused (CSRF).
- The password column is never in a response and can never be `fillable`.

## The parts

| Part | What it says |
|---|---|
| `AuthUsers` | the users table, and which column is the login, the password hash, the verification time |
| `SessionTable` | the table for sessions, refresh tokens, API keys and one-use mail tokens |
| `Store` | where those live: `Store::table(..)`, `Store::redis(..)` (feature `redis`), `Store::memory()` (tests) |
| `Guard` | how a caller is recognized: a session cookie, an opaque bearer token, a JWT (feature `jwt`) or an API key |
| `api.auth(name, guard)` | the routes, under `/api/{name}/..`, one statement each |
| `auth::required(name)` | the middleware that lets only signed-in callers through |

The golden project names its tables like this:

```rust golden=src/auth.rs#auth_tables
```

and its migration adds `password_hash` and `email_verified_at` to `users`, plus the
`auth_sessions` table (`migrations/*/0005_auth.sql`). A column of the wrong type stops the app
at startup with `KERVAN-E074`.

## The routes

```rust golden=src/auth.rs#auth_routes
```

| Method | Body | Answer |
|---|---|---|
| `register()` | the login, `password`, the `fillable` fields | `201`, signed in at once |
| `login()` | the login, `password` | `200`; `401 auth.invalid_credentials` |
| `refresh()` | `refresh_token` (or its cookie) | `200` with new tokens |
| `logout()` / `logout_everywhere()` | | `204` |
| `me()` | | the user row, shaped by `.view(..)` |
| `password_forgot()` | the login | always `204`; mails a token |
| `password_reset()` | `token`, `password` | `204`; every sign-in ends |
| `password_change()` | `current_password`, `password` | `204`; the other sign-ins end |
| `send_verification_email()` / `verify_email()` | / `token` | `204` |
| `sessions()` / `end_session()` | | the user's sign-ins / end one |
| `create_key()` / `keys()` / `delete_key()` | `label` | API keys (on an `api_key` guard) |

Each route takes `.path(..)` to rename it, `.middleware(..)` and `.rate_limit(..)`. `login` has
`.before_login(..)` and `.require_verified()`. `register` has `.fillable(..)`, `.validation(..)`,
`.timestamps(..)` and hooks. Routes that set a password take `.password_rules(..)`. The default
is `required(), min(8), max(128)`.

The mail routes call a function of yours. It runs on its own task after the token is stored:

```rust golden=src/auth.rs#auth_mail
```

## Guarding endpoints

```rust
posts.insert().middleware(auth::required("auth"));                      // 401 without a sign-in
posts.paginate(PAGINATE_DEFAULTS).middleware(auth::optional("auth"));   // everyone; the caller when signed in
```

The middleware stores an `Authenticated` on the request, so later steps know who calls. A route
reads it with `auth::caller(..)`:

```rust golden=src/auth.rs#whoami
```

A hook reads it with `ctx.req.extension::<Authenticated>()`. Its `user_id_i64()` gives the id.
The OpenAPI document of every guarded endpoint names the security scheme and its `401`.

### Visitors too: `auth::optional`

`auth::optional("auth")` refuses no one. A signed-in caller gets `Authenticated` on the request,
a visitor goes on without it. A credential that is present but wrong (an expired session, a bad
key) is still a `401`, and a cookie request from a site the API does not trust is still a `403`.

Use it where an endpoint answers everyone but shows more to some callers. In the example app the
posts [row scope](09-row-scopes.md) shows a signed-in user their own drafts as well as the
published posts; the posts routes and `GET /api/users/{id}` (for `?with=posts`) carry
`auth::optional("auth")` so the scope knows who calls:

```rust golden=src/tables/posts.rs#visible_posts
```

In the OpenAPI document an optional sign-in is one more alternative, the empty one, and there is
no `401`:

```json
"security": [{ "auth": [] }, {}]
```

A generated client may send the credential or leave it out.

## Who may write what

Authentication says who signed in. Which rows and columns that person may change is a
[policy](10-actor-and-policies.md): one per table, run on every endpoint that writes it. The
policy reads an **actor** you build from what the guard stored.

## API keys

Scripts use keys that a signed-in user makes. A second auth with an `api_key` guard holds them.
Its routes are guarded by the first auth's sign-in:

```rust golden=src/auth.rs#api_keys
```

The key is in the `201` answer only, once. Only its digest is stored.

## Other clients

Choose the guard by who calls. Several auths can run side by side.

```rust
// A mobile app, or an SPA on another domain: bearer tokens, rotating refresh tokens.
let guard = Guard::bearer(Store::table(SESSIONS))
    .ttl(Duration::from_secs(15 * 60))
    .refresh(Refresh::rotating(Duration::from_secs(30 * 24 * 3600)));

// JWT (feature `jwt`), when other services must check the token without asking the API.
let guard = Guard::jwt(JwtKeys::eddsa_pem(&private_pem, &public_pem))
    .issuer("https://api.example.com")
    .refresh(Refresh::rotating(Duration::from_secs(7 * 24 * 3600)).in_cookie("refresh"))
    .store(Store::table(SESSIONS))
    .trusted_origins(["https://app.example.com"]);

// Tokens another server issues (feature `jwks`): verified with its published keys.
let guard = Guard::jwt(JwtKeys::jwks("https://auth.example.com/.well-known/jwks.json"))
    .issuer("https://auth.example.com");
```

A JWT cannot be revoked before it expires, so keep its `ttl` short. A long ttl, or a JWT
without refresh, is allowed: it is your call. The same keys can check
[MCP](../05-api-and-clients/04-mcp.md) tokens with `McpAuth::jwt(..)`.

## What startup refuses

A setting that would be unsafe or cannot work stops the app before it serves a request:

- a cookie guard without `.trusted_origins([..])` (`KERVAN-E072`);
- an HS256 secret under 32 bytes (`KERVAN-E073`);
- the password column in a `fillable` list (`KERVAN-E076`);
- `auth::required("..")` naming an auth that does not exist (`KERVAN-E071`).

Each check has a way out that takes a written reason, such as `.csrf_disabled("why")` or
`.insecure_cookies("why")`. The full list is on the [errors](../05-api-and-clients/03-errors.md)
page.

## From a web or mobile app

The JavaScript client sends a session cookie with `credentials: "include"` and nothing else. For
bearer tokens, `auth: bearer({ refresh: "auth/refresh" })` adds the token to each request and
refreshes it once when it expires: see [signing in](../05-api-and-clients/05-js-client.md#signing-in).
