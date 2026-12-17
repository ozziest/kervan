# Hooks, events and middlewares

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

## Signatures

```rust
use kervan::prelude::*;
use crate::app::{AfterInsert, BeforeInsert, ListQuery};
use crate::schema::users;

// Hook: awaited. Returns the context (possibly changed) or stops the request.
pub async fn normalize_email(mut ctx: BeforeInsert) -> HookResult<BeforeInsert> {
    let email = ctx.form.require_str(users::EMAIL)?.to_lowercase();
    ctx.form.set(users::EMAIL, email);
    Ok(ctx)
}

pub async fn email_must_be_unique(ctx: BeforeInsert) -> HookResult<BeforeInsert> {
    let mut query = SelectQuery::new(&users::TABLE);
    query.where_eq(users::EMAIL, ctx.form.require_str(users::EMAIL)?)?;
    if ctx.db.exists(&query).await? {
        return Err(ApiError::bad_request("user.email_taken", "The email is already in use.").into());
    }
    Ok(ctx)
}

// Event: started, not awaited. Gets a copy of the context; its `db` is the pool, never the transaction.
pub async fn send_welcome_email(ctx: AfterInsert) -> TaskResult {
    ctx.state.mailer.send_welcome(ctx.item.require_str(users::EMAIL)?).await
}

// before_query hooks narrow the query with what the request says (a narrowed-away row is a
// 404 on show/update/delete). A constant condition is `.where_eq(..)` on the endpoint instead.
// A rule for every endpoint of the table (who sees which rows) is its row scope ("Row scopes" in access.md).
// paginate and list_all share `ListQuery`, so attach the same hook to both.
pub async fn only_own_posts(mut ctx: ListQuery) -> HookResult<ListQuery> {
    let user = ctx.req.extension::<CurrentUser>().ok_or_else(|| ApiError::unauthorized("auth.required", "Unauthorized"))?;
    ctx.query.where_eq(posts::USER_ID, user.id)?;
    Ok(ctx)
}
```

| Kind | Method | Runs | Can stop the request | Rolled-back request |
|---|---|---|---|---|
| Hook | `.before_insert(f)` (the slot's name) | at its slot; awaited | yes (`Err`) | – |
| Event | `.before_insert_event(f)` (slot + `_event`) | starts at its slot | no | **still ran** |
| Commit event | `.after_commit_event(f)` | after success (< 400) and commit | no | **never runs** |

**Rule:** anything that cannot be undone, such as mail, SMS, a webhook or a payment, goes in
`after_commit_event`. `*_event` is for logs and metrics only. Events live in memory, so a crash
can lose one. Work that must survive a crash needs an outbox table, which Kervan does not provide.

Entries in a slot run in the order you call them. If a hook fails, later hooks and events in that
slot do not start. Errors and panics inside an event are logged and never reach the client.

## Slots and context types

| Endpoint | Slot | Context | Fields besides `req`, `db`, `state`, `endpoint` |
|---|---|---|---|
| insert | before_insert | `BeforeInsert` | `form: Record`; with `.nested(..)`: `ctx.nested_rows(name)` → `&[Record]`, `nested_rows_mut(name)`, `nested_keys(name)`, the related rows / keys about to be written |
| insert | after_insert | `AfterInsert` | `form`, `item: Record`; `ctx.nested("name")` → `&[Record]`, the rows a `.nested(..)` relation wrote ([nested-writes.md](nested-writes.md)) |
| upsert | before_upsert / after_upsert | `BeforeInsert` / `AfterInsert` | as insert |
| bulk_insert | before_insert / after_insert, once per item | `BeforeInsert` / `AfterInsert` | as insert; `req.body()` is the item |
| bulk_patch | before_patch / after_patch, once per row | `BeforeUpdate` / `AfterUpdate` | as patch; `req.body()` is `set` |
| bulk_delete, bulk_force_delete | before_delete / after_delete, once per row | `BeforeDelete` / `AfterDelete` | as delete |
| paginate, cursor_paginate, list_all, search | before_query | `ListQuery` | `query: SelectQuery`, `page: Option<PageRequest>` (`None` on list_all and cursor_paginate), `conditions` (`fields`, `sort`, `filter`, `with`, `trashed()`) |
| paginate, search | after_query | `PageResult` | `conditions`, `result: Page` (`total: Option<u64>`, `None` with `without_total`; `has_next`) |
| cursor_paginate | after_query | `CursorResult` | `conditions`, `result: CursorPage` (`data`, `per_page`, `next`, `previous`, `has_next`, `has_previous`; the cursors are already made) |
| list_all | after_query | `AllResult` | `conditions`, `result: Vec<Record>` |
| show | before_query | `ShowQuery` | `query`, `conditions` |
| show | after_query | `ShowResult` | `conditions`, `item` |
| update, patch, delete, force_delete | before_query | `ItemQuery` | `query` |
| update, patch, delete, force_delete | after_query | `FoundItem` | `query`, `item` |
| update | before_update / after_update | `BeforeUpdate` / `AfterUpdate` | `item`, `form`; with `.nested(..)`: before: `ctx.nested_rows(name)`, `nested_rows_mut`, `nested_keys`; after: `ctx.nested(name)`, `ctx.removed(name)` ([nested-writes.md](nested-writes.md)) |
| patch | before_patch / after_patch | `BeforeUpdate` / `AfterUpdate` | `item`, `form` (only the sent fields); nested as update |
| delete, force_delete | before_delete / after_delete | `BeforeDelete` / `AfterDelete` | `item` |
| a `.nested(..)` relation | `.input` / `.before_each` / `.before_write`, `.after_write`, `.before_remove` | `NestedInput<S, T>` / `NestedRow<S>` / `NestedRows<S>` | input: `action`, `name`, `body: T`, `parent`, `ctx.create(rows)`, `ctx.link(keys)`; row: `action`, `name`, `index`, `parent`, `row`; rows: `action`, `name`, `parent`, `rows` ([nested-writes.md](nested-writes.md)) |
| attach, detach, sync | before_link | `BeforeLink` | `parent: Value`, `linked: Vec<Value>` (now), `attach`, `detach` (the change), `values` (pivot columns of new links: `ctx.set(column, value)`) |
| attach, detach, sync | after_link | `AfterLink` | `parent`, `attached`, `detached` |
| paginate, list_all, show (an `Include`) | `Include::before_query` (hook only, "Related rows" in [queries.md](queries.md)) | `IncludeQuery` | only `req`, `db`, `include: &'static str`, `query` (no `state`, no `endpoint`) |
| any | middleware (hook only, "Middlewares" in this file) and custom route handler | `RequestCtx` | `endpoint: Option<EndpointInfo>` (`None` outside a resource) |
| any | after_commit (event only) | last context: `AfterInsert`, `PageResult`, `AllResult`, `ShowResult`, `AfterUpdate`, `AfterDelete`, `AfterLink` | – |

These are the common fields:

- `ctx.req`: `param(name)`, `query_param(name)`, `header(name)`, `bearer_token()`, `body()`,
  `method()`, `path()`, `language()`, `client_ip()`, `client_ip_source()`, `file(name)`, `files()`, `extension::<T>()`
  and `insert_extension(value)`.
- `ctx.db`: `Db`.
- `ctx.state`: `Arc<AppState>`.
- `ctx.endpoint`: `resource`, `kind` (`EndpointKind::Insert`, `Upsert`, `BulkInsert`, `BulkPatch`,
  `BulkDelete`, `BulkForceDelete`, `Paginate`, `CursorPaginate`, `Search`, `ListAll`, `Show`, `Update`, `Patch`,
  `Delete`, `ForceDelete`, `Attach`, `Detach`, `Sync`, `Custom`), `table`,
  `id_param`, `soft_delete: Option<Column>` and `through: Option<Relation>`. In middlewares and custom handlers it is an `Option`.

## What a hook returns

| Return | Response | Transaction |
|---|---|---|
| `Ok(ctx)` | the flow continues | – |
| `Err(ApiError::..(code, message).into())` | `<status> {"code", "message", "params"}` | rollback |
| `Err(Halt::respond(Response::ok(json!(..))))` | exactly that response; commit events do not run | commit if < 400 |
| `?` on a DB error, `Halt::internal(..)`, or a panic | `500 internal`, detail logged | rollback |

`ApiError` constructors take a code of your own and an English message: `bad_request(code, msg)`,
`unauthorized(..)`, `forbidden(..)`, `not_found(..)`, `new(StatusCode::CONFLICT, code, msg)`, plus
`internal(err)` (code `internal`, `err` only logged). `.param(name, value)` adds a param (a limit
or a name, never the client's value); `.header(name, value)` a response header. Name codes by what
happened: `order.paid`, `user.email_taken`.

## `Record` (`ctx.form`, `ctx.item`)

| Read | Missing or null | Wrong type |
|---|---|---|
| `get(col) -> Option<&Value>` | `None` | raw value |
| `opt_str/opt_i64/opt_f64/opt_bool(col) -> Result<Option<_>, Halt>` | `Ok(None)` | error (500) |
| `require_str/require_i64/require_f64/require_bool(col) -> Result<_, Halt>` | error (500) | error (500) |

Writes: `set(col, value)`, `remove(col)` and `set_extra("name", v)`. `set_extra` adds an
output-only field; if one ends up in a form, the write refuses to run and returns 500. There is no
`get_str`/`unwrap_or_default` pattern: a missing field is an error, never a silent default.

**Typed structs (optional).** With a `[structs]` section in `kervan.toml`, `kervan schema pull`
adds two structs to each table file. Every table must have a name; plural → singular is never
guessed:

```toml
[structs]
users = "User"
```

```rust
use crate::schema::users::{User, UserForm};

let user: User = ctx.item.read()?;         // every column typed; nullable → Option<T>
send_mail(&user.email).await?;

let sent: UserForm = ctx.form.read()?;     // every field Option: None = not sent
if let Some(name) = sent.name { /* .. */ }
ctx.form.write(&UserForm { name: Some("Ada".into()), ..UserForm::default() });
```

- Types: `BigInt` → `i64`, `Integer` → `i32`, `Real` → `f64`, `Boolean` → `bool`, text →
  `String`, `Timestamp` → `kervan::types::DateTime<Utc>`, `Date` → `kervan::types::NaiveDate`,
  `Time` → `kervan::types::NaiveTime`, `Uuid` → `kervan::types::Uuid`,
  `Numeric` → `kervan::types::Decimal`, `Json` → `serde_json::Value`, `Blob` → `Vec<u8>`.
- In `UserForm`, a nullable column is `Option<Option<T>>`: `None` = not sent, `Some(None)` = sent
  as `null`.
- `read()` on a row that lacks a column, or has another type, is a 500 that names the column.
- `write(&form)` sets only the `Some` fields; it can set any column, so only fillable ones belong
  there in practice.
- Hook signatures do not change: `Record` is still what moves; a struct is a typed view of it.
- `kervan schema check` compares the structs too.

## Queries in hooks

```rust
let mut query = SelectQuery::new(&posts::TABLE);
query.where_eq(posts::USER_ID, user_id)?;      // value converted to the column type; mismatch = 500
query.where_not_null(posts::CREATED_AT)?;      // also where_null, order_by(col, Order::Desc), limit, offset
let rows: Vec<Record> = ctx.db.all(&query).await?;
let first: Option<Record> = ctx.db.first(&query).await?;
let exists: bool = ctx.db.exists(&query).await?;
let count: u64 = ctx.db.count(&query).await?;

// writes (hooks, events, custom routes): schema columns only, values converted by column type
let stored: Record = ctx.db.insert(&audit::TABLE, &Record::new().with(audit::ACTION, "signup")).await?;
let updated: Option<Record> = ctx.db.update(&users::TABLE, 7, &Record::new().with(users::NAME, "Ada")).await?;
let deleted: u64 = ctx.db.delete(&users::TABLE, 7).await?;
```

Raw SQL, for what `SelectQuery` cannot say (joins, `GROUP BY`, window functions):

```rust
let rows: Vec<Record> = ctx.db.raw(
    "SELECT u.name, COUNT(p.id) AS posts FROM users u LEFT JOIN posts p ON p.user_id = u.id \
     WHERE u.age >= $1 GROUP BY u.id, u.name",
    [json!(18)],
).await?;
let changed: u64 = ctx.db.raw_execute("UPDATE users SET age = age + 1 WHERE id = $1", [json!(7)]).await?;
```

- The SQL is a `&'static str`: text you wrote in code. Never build it with `format!`; put
  every value in the params, bound as `$1`, `$2` ... on every backend (`?` is refused). On
  MySQL, Kervan turns `$N` into `?` outside strings, quoted names and comments, and refuses SQL
  it cannot read that way (500 before anything runs). One statement per call.
- The param count must equal the highest `$N`, or it is a 500 before anything runs. Params are
  JSON scalars; pass JSON as text and cast it (`$1::jsonb` on Postgres). On Postgres, cast a
  text param to the column's type when it is not text (`$1::uuid`, `$1::timestamptz`). `null`
  needs no cast. MySQL converts text params on its own and has no `::` casts.
- Rows are `Record`s keyed by column name, typed by what the database reports. A type with no
  JSON form (dates, intervals ...) is a 500 that says to cast it (`::text`).
- Raw SQL skips everything Kervan adds to its own queries: soft delete, parent links,
  `.where_eq`, views. It runs in the request transaction when there is one.

A value that does not fit its column in these calls is a 500, because it comes from code. Check
client data with the endpoint's validation, or with `kervan::form::validate`, before writing it.

Inside a `.transaction()` endpoint, `ctx.db` is the request transaction, so hooks see uncommitted
writes. Never move `ctx.db` into `tokio::spawn`. Once the request ends, that handle fails loudly.
Use an event instead.

## Unit-testing a hook (no HTTP, no DB)

The test sits next to the hook, in `#[cfg(test)] mod tests` (`golden/src/tables/users.rs`):

```rust golden=src/tables/users.rs#hook_unit_test
#[tokio::test]
async fn lowercases_the_email() -> Result<(), Halt> {
    let state = AppState::new(Arc::new(Mailer::new()), String::new(), std::env::temp_dir());
    let endpoint = EndpointInfo::test(&users::TABLE, EndpointKind::Insert);
    let ctx = BeforeInsert::test(state, endpoint, Record::new().with(users::EMAIL, "Ada@Example.COM"));

    let ctx = normalize_email(ctx).await?;

    assert_eq!(ctx.form.require_str(users::EMAIL)?, "ada@example.com");
    Ok(())
}
```

Every context type has a `test(..)` constructor; the arguments are its slot fields in order:

| Constructor | Arguments after `(state, endpoint, ..)` |
|---|---|
| `RequestCtx::test` | `(state, Option<EndpointInfo>)`; it takes no `endpoint` argument |
| `BeforeInsert::test` / `AfterInsert::test` | `form` / `form, item` |
| `ListQuery::test` | `query` (`page` is `None`; set it for a paginate hook) |
| `PageResult::test` / `AllResult::test` | `result: Page` / `result: Vec<Record>` |
| `ShowQuery::test` / `ShowResult::test` | `query` / `item` |
| `ItemQuery::test` / `FoundItem::test` | `query` / `query, item` |
| `BeforeUpdate::test` / `AfterUpdate::test` | `item, form` |
| `BeforeDelete::test` / `AfterDelete::test` | `item` |

`db` connects only if a query runs. The request is `Request::test()`; to test headers or path
params, replace it: `ctx.req = Request::test().with_header("authorization", "Bearer x").with_param("user_id", "7");`
(see the `require_admin` test in `golden/src/middlewares.rs`).

## Middlewares

A middleware has the hook shape on `RequestCtx`. It runs before the transaction opens and before
the handler, so a rejected request never opens a transaction or touches the table.

```rust golden=src/middlewares.rs#require_admin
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
```

```rust
// in a later hook of the same request:
let admin = ctx.req.extension::<Admin>().ok_or_else(|| ApiError::forbidden("auth.forbidden", "Forbidden"))?;
```

```rust
posts.middleware(auth::required("auth"));                      // every endpoint, first (sign-in: auth.md)
posts.delete().middleware(middlewares::require_admin);         // then this one
```

- Order: resource middlewares in call order, then endpoint middlewares in call order. An endpoint
  cannot remove a resource middleware.
- `Err(..)` stops the request with that error. `Err(Halt::respond(..))` answers directly.
- `ctx.db` in a middleware is the pool, never the transaction.
- `extension::<T>()` returns `None` when no middleware on this route stored a `T`. Handle the
  `None`; do not assume the middleware is attached. Use your own types (not `String`) as keys.
- Compare secrets with a constant-time comparison (golden `constant_time_eq` in `src/middlewares.rs`), not `==`.
- Middlewares show up in `--explain` as `▸ middleware <path::to::fn>`.

**Rate limits** are counted by a `RateLimit` value. Each value owns its counters, so create each
limit once, keep it in `AppState`, and check it in a middleware:

```rust golden=src/app.rs#app_state
/// Services shared by every request: `ctx.state.mailer`. A missing field is a compile error.
pub struct AppState {
    pub mailer: Arc<Mailer>,
    /// The bearer token `middlewares::require_admin` accepts (env `ADMIN_TOKEN`).
    pub admin_token: String,
    /// Sign-ups per client IP (`middlewares::limit_signups`). One value: its counters are shared.
    pub signup_limit: RateLimit,
    /// Where `routes::upload` writes files (env `UPLOAD_DIR`).
    pub upload_dir: PathBuf,
}

impl AppState {
    pub fn new(mailer: Arc<Mailer>, admin_token: String, upload_dir: PathBuf) -> Self {
        let signup_limit = RateLimit::new("signup", 20, Duration::from_secs(60));
        Self { mailer, admin_token, signup_limit, upload_dir }
    }
}

pub type Api = kervan::Api<AppState>;

// Middleware context, then hook contexts (one per slot).
pub type RequestCtx = kervan::RequestCtx<AppState>;
```

```rust golden=src/middlewares.rs#signup_limit
/// Sign-ups: 429 after too many from one client IP in a minute.
pub fn signup_limit() -> DocumentedMiddleware<AppState> {
    DocumentedMiddleware::new(limit_signups).rate_limited()
}

/// 429 after too many sign-ups from one client IP in a minute (see `AppState::signup_limit`).
pub async fn limit_signups(ctx: RequestCtx) -> HookResult<RequestCtx> {
    ctx.state.signup_limit.check(&ctx.req).await?;
    Ok(ctx)
}
```

- It uses fixed windows. Over the limit, the response has `Retry-After`, `X-RateLimit-Limit` and
  `X-RateLimit-Remaining: 0`. `.header_prefix("Login")` changes the header names to
  `X-Login-Limit` and `X-Login-Remaining`.
- `.key(..)` decides whose requests count together:
  - `KeyBy::Ip` (default): `ctx.req.client_ip()`, found as `AppConfig::client_ip` says (below).
  - `KeyBy::Header("x-api-key")`.
  - `KeyBy::custom(|req| ..)`.
- Counters live in the process by default. `.store(redis_store)?` (feature `redis`) shares them
  between server processes; it returns `Err(Error::Config)` when the store has no
  `.key_secret(..)`, so a limit never runs on a store that would keep client keys in clear; `.fail_closed()` refuses requests with `503` while Redis is
  unreachable (default: let them through, with a `warn`).

**Client address** (`AppConfig::client_ip`). `req.client_ip()` (rate limits, cache scope `.ip()`,
the inspector) is the TCP peer unless you name the proxies you trust:

```rust
AppConfig { client_ip: ClientIp::direct(), ..AppConfig::default() }                        // default: no header is read
AppConfig { client_ip: ClientIp::forwarded_for(["10.0.0.0/8"]), ..AppConfig::default() }   // nginx, Traefik, a load balancer
AppConfig { client_ip: ClientIp::cloudflare(), ..AppConfig::default() }                    // Cloudflare
AppConfig { client_ip: ClientIp::cloudflare().behind(["10.0.0.0/8"]), ..AppConfig::default() } // Cloudflare → your load balancer → app
```

- A header is read only when the TCP peer is on the list; a client that connects directly
  cannot pick its own address.
- `forwarded_for(..)`: `X-Forwarded-For` is read from the right; the first address that is not
  one of your proxies is the client. The leftmost value (client-written) is never trusted.
- `cloudflare()`: `CF-Connecting-IP`, only from `kervan::http::CLOUDFLARE_RANGES`
  (`.with_ranges([..])` replaces them). Also block the origin to everyone else (firewall,
  Authenticated Origin Pulls or Cloudflare Tunnel): Cloudflare's own docs say a Cloudflare
  address alone does not prove the request went through your zone.
- Behind a proxy with the default `direct()`, every client has the proxy's address: one rate
  limit bucket for all.
- `req.client_ip_source()`: `tcp`, `x-forwarded-for` or `cf-connecting-ip`.
- A range that is not an address or CIDR, a `/0` range or an empty list is `KERVAN-E100` at startup.

**Redis** (cargo feature `redis`). One `RedisStore` serves the cache and the rate limits:

```rust
let redis = RedisStore::connect(&std::env::var("REDIS_URL")?).await?   // fails at startup if unreachable
    .key_secret(&kervan::env::required("KERVAN_REDIS_SECRET")?)?;      // ≥ 32 bytes
api.cache_store(redis.clone()).cache_scopes(PER_CALLER, [PUBLIC]);
let login = RateLimit::new("login", 5, Duration::from_secs(60)).store(redis.clone())?.fail_closed();
```

- `.key_secret(..)` is required for the cache (`KERVAN-E040`) and for rate limits
  (`RateLimit::store` returns an error) and must be the same in every process, so they find each
  other's entries and counters. Keys hold keyed BLAKE3 hashes, never cookies, tokens, addresses or
  header values. At least 32 bytes (`openssl rand -hex 32`), else
  `Error::Config` at startup. A new secret leaves the old entries unreachable until their ttl.
- Keys: cache entries `<Cache prefix>:<scope name>:<keyed hash>` (default prefix `kervan-cache`), tag sets
  `<namespace>:tag:<table>`, counters `<namespace>-rate-limit:<name>:<keyed hash of the client key>`. The namespace
  is `kervan`; `.namespace("my-api")` keeps two apps on one Redis apart (give their `Cache`s
  different `.prefix(..)` too).
- An outage never fails a request by itself: each Redis call gives up after 1 second, the request
  runs without the cache, and a rate limit lets it through unless `.fail_closed()`. Every case
  logs a `warn`. A write that could not clear the cache leaves entries until their ttl.
- Tag invalidation is one atomic step (a Lua script), so an entry stored meanwhile keeps its tag.
- Counters live in memory, in this process. Several instances count separately, and a restart
  resets them.
