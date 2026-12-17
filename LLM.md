# Kervan: Guide for LLM Agents

Kervan version: 0.0.5

This guide belongs to that version of the `kervan` crate, and it ships inside it: this file and
the `llm/` folder next to it. If you are reading it anywhere else (a project's root, a website,
a copy in your memory), find the copy of the version in the project's `Cargo.lock` instead (the
project's `LLM.md` says how) and read that one.

Kervan is a Rust framework that turns a database table into a REST resource. Every behavior is
written out in the code; nothing is discovered or derived. When this guide and your memory
disagree, **this guide wins**. Copy the patterns in `golden/`, the reference project.

Status: early, not production-ready. Only the features this guide describes exist. "Not
implemented yet" below lists what does **not** exist yet. Do not invent methods.

## How to read this guide

This file holds what every task needs: the rules, the project layout, the workflow, testing,
what does not exist, and the common mistakes. **Read all of it first.** Each feature has its own
file in `llm/`, next to this one. Before you write code for a feature, **read its whole file**;
a feature you have not read about does not work the way you guess. A task usually needs one to
three of them. The files link to each other where features meet; follow those links.

| When the task touches | Read |
|---|---|
| `main.rs`, `lib.rs`, `app.rs`: config, `AppState`, the type aliases, `build()`; a new project | [llm/app.md](llm/app.md) |
| migrations, column types on SQLite / Postgres / MySQL, the generated `src/schema` | [llm/schema.md](llm/schema.md) |
| any endpoint: `api.resource(..)`, `insert` / `show` / `paginate` / `update` / `patch` / `delete`, fields, which method exists on which endpoint, soft delete, `.under(..)`, views, custom routes, upsert | [llm/resources.md](llm/resources.md) (always, for endpoint work) |
| hooks, events, `ctx.form` / `ctx.item`, queries in hooks, middlewares, rate limits, client IP | [llm/hooks.md](llm/hooks.md) |
| validation rules, `must_exist`, error languages | [llm/forms.md](llm/forms.md) |
| pages, `fields`, `sort`, `?q=` filters, `trashed`, `?with=` includes, cursor pages | [llm/queries.md](llm/queries.md) |
| `has_one`, `has_many`, `through`, shared tables (`where_eq`), pivot tables, `attach` / `detach` / `sync` | [llm/relations.md](llm/relations.md) |
| a body that writes related rows too: `insert().nested(..)` | [llm/nested-writes.md](llm/nested-writes.md) (and [llm/relations.md](llm/relations.md)) |
| sign-in, sessions, tokens, JWT, API keys, `auth::required` | [llm/auth.md](llm/auth.md) |
| who sees which rows (`api.scope`), who is asking (`api.actor`), who may write what (`api.policy`) | [llm/access.md](llm/access.md) |
| `bulk_insert` / `bulk_patch` / `bulk_delete`, `patch_where` / `delete_where` | [llm/bulk.md](llm/bulk.md) |
| ETag, `If-Match`, `.version(..)` | [llm/concurrency.md](llm/concurrency.md) |
| response cache | [llm/cache.md](llm/cache.md) |
| full-text search, `SearchIndex`, OpenSearch | [llm/search.md](llm/search.md) |
| MCP: routes as tools for models | [llm/mcp.md](llm/mcp.md) |
| the JavaScript / TypeScript client (`kervan-client`) | [llm/client-js.md](llm/client-js.md) |
| the request inspector (`kervan inspect`) | [llm/inspector.md](llm/inspector.md) |
| database URLs, TLS, the pool, MySQL / MariaDB, `.transaction()` | [llm/databases.md](llm/databases.md) |
| an error body's `code`, or a `KERVAN-E…` build error at startup | [llm/errors.md](llm/errors.md) |

A `KERVAN-E…` code is a build check: [llm/errors.md](llm/errors.md) says what each one means,
and the feature's file says how to write it right.

---

## Rules

1. **Nothing is implicit.** A route exists only through an endpoint statement
   (`users.insert()`, `users.paginate(..)` ...). Query features are closed. Names are written
   as-is: a table is not pluralized and a path is not changed in case.
2. **The declaration holds API features; hooks hold business logic.** A table file says *what*
   the API offers (fields, validation, transactions). Hook functions say *how the business
   behaves*.
3. **No macros in user code.** Do not write derive or attribute macros for Kervan. `#[tokio::test]` in
   tests is fine. `main` builds the Tokio runtime by hand.
4. **Named functions, not closures**, for hooks and events. Named functions show up by name in
   `--explain` and can be unit tested.
5. **Use the schema consts** (`users::EMAIL`), never strings, for columns.
6. **Safety.** Kervan has no `unsafe` code, and request code has no `unwrap`/`expect`. Every client
   value is converted to its column type before SQL runs, and SQL text comes only from schema
   consts.

---

## Project layout (from `golden/`)

```
my-api/
├── Cargo.toml
├── kervan.toml                 # CLI settings (schema pull, migrate new)
├── migrations/sqlite/*.sql     # plain SQL, one folder per backend ("Migrations for several databases" in llm/schema.md)
├── migrations/postgres/*.sql
├── migrations/mysql/*.sql
└── src/
    ├── main.rs                 # runtime, config, Database::connect, build, run
    ├── lib.rs                  # pub fn build(..) -> BuiltApp<AppState>: one line per table (used by main and tests)
    ├── app.rs                  # AppState + type aliases (written once)
    ├── auth.rs                 # optional: sign-in, AuthUsers, SessionTable, api.auth(..) routes (llm/auth.md)
    ├── shared.rs               # what several tables use: PAGINATE_DEFAULTS, views, presets
    ├── middlewares.rs          # your own middlewares (an admin token, rate limits)
    ├── mcp.rs                  # optional: MCP profiles, which routes models may call (llm/mcp.md)
    ├── routes.rs               # custom routes that belong to no table (GET /api/health)
    ├── services.rs             # services the hooks reach through ctx.state (Mailer)
    ├── translations.rs         # optional: api.translate(..) hook, error text by code and language
    ├── schema/                 # GENERATED by `kervan schema pull`. Never edit by hand.
    └── tables/                 # one file per table, named after the table (never a URL)
        ├── mod.rs              # mod users; pub use users::users; ...
        ├── users.rs            # pub fn users(api: &mut Api): one statement per endpoint, then hooks
        ├── posts.rs            # pub fn posts(..) for /posts, pub fn user_posts(..) for /users/{user_id}/posts
        ├── post_tags.rs        # a pivot table: the posts ↔ tags relation and /posts/{post_id}/tags ("Many-to-many" in llm/relations.md)
        ├── notes.rs            # a shared table (target_type, target_id): POST_NOTES with .where_eq and /posts/{post_id}/notes ("Relations" in llm/relations.md)
        └── tags.rs             # a table made by a preset: a few lines
```

Rules of the layout:

- **One table, one file.** A table file always reads in the same order:
  1. what its endpoints share: field lists (`const FIELDS: [Column; 3] = [..]`), relations
     (`const AUTHOR: Relation = ..`), rules (`fn validation() -> Rules`);
  2. `pub fn <table>(api: &mut Api)`: the `api.resource(..)` line, resource-wide settings
     (`soft_delete`, `view`, `middleware`), then **one statement per endpoint**;
  3. the hooks: plain `async fn`s, then their unit tests.
- **A file is a table, not a URL.** The URL comes from the `api.resource("users", ..)` line. A
  table published under another (`.under(..)`) is a second function in its own table's file
  (`posts::user_posts`).
- **One owner.** What only one table uses stays in that table's file. What several tables use
  lives in `shared.rs` (views, presets, `PAGINATE_DEFAULTS`); two table files never import each
  other. Middlewares live in `middlewares.rs`.
- **A relation lives in the table it starts from** (`posts.rs` holds `AUTHOR`, `posts → users`).
  The other direction, if you need it, is a separate const in the other table.
- **A file that grows past a screen splits by topic, not by kind**: `tables/users.rs` can move
  its hooks to `tables/users/hooks.rs` (`mod hooks;` in `users.rs`). The endpoint statements stay
  in `users.rs`.
- **Tests mirror the tables.** Unit tests of hooks sit next to them (`#[cfg(test)] mod tests`).
  HTTP tests are `tests/integration/<table>.rs`.

File names mean nothing to Kervan. Files are connected only through `mod` and function calls.

---

## Workflow

```bash
docker compose up -d                       # Postgres for tests (port 55432)
kervan migrate new add_tags                # next empty file in each [migrations] dirs folder
cargo run -- migrate                       # applies what is not applied yet (status | revert)
kervan schema pull                            # writes src/schema/*.rs from the live DB
cargo run -- kervan routes                    # list routes
cargo run -- kervan routes --explain "POST /api/users"   # steps of one route
cargo run -- kervan routes --json             # machine-readable
cargo run -- kervan openapi > openapi.json    # the OpenAPI 3.1 document, without serving
cargo run -- kervan inspect last-error        # the running app's last failed request, as text (llm/inspector.md)
cargo run -- kervan mcp tools                 # MCP profiles and their tools (llm/mcp.md)
cargo run -- kervan mcp serve reader          # one MCP profile over stdio, for local clients (llm/mcp.md)
cargo test                                 # each integration test runs on SQLite and Postgres
KERVAN_TEST_MYSQL_URL="mysql://root:pw@127.0.0.1:3306/kervan?ssl-mode=required" \
  cargo test --features kervan/mysql         # ... and on MySQL / MariaDB
```

`kervan` (crate `kervan-cli`):

- `kervan new <name> [--kervan-path <path>]` writes a project skeleton that compiles, in the layout
  above, and refuses a non-empty directory. Its `LLM.md` is a pointer, not a copy: it tells an
  agent how to find this guide inside the `kervan` crate of `Cargo.lock`, so it never goes out of
  date. Install the command with `cargo install kervan-cli`
  (add `--features mysql` for MySQL / MariaDB). The project depends on `kervan` from crates.io at
  the command's version; `--kervan-path <checkout>/crates/kervan` makes it depend on a local
  checkout instead (for working on Kervan itself).
- `kervan schema pull` writes `src/schema`.
- `kervan schema check` exits 1 on drift (for CI). It also prints a warning, without failing,
  when the project's `LLM.md` is an old full copy of the guide from another `kervan` version.
- `kervan llm` prints the folder of the guide that matches `Cargo.lock` (the `kervan` crate the
  project builds with, found with `cargo metadata`): `LLM.md` and `llm/` are in it. It also
  writes the pointer `LLM.md` to the project's root when there is none, or when the file there is
  an old full copy of the guide. Errors: no `kervan` dependency, two `kervan` versions in the
  build, or a `kervan` version that ships no guide (0.0.2 and older).
- `kervan migrate new <name> [--reversible]` writes the next empty migration in each folder of
  `[migrations] dirs` ("Migrations for several databases" in [llm/schema.md](llm/schema.md)). Applying them is the app's job: `cargo run -- migrate`.
- `kervan relations suggest` prints `Relation` drafts from the database's foreign keys. It writes
  nothing: copy what you need into `src/tables/<table>.rs` and fix the names.
- `kervan routes ..` runs `cargo run -- kervan routes ..`.

Two programs, because some commands need your app's code and some must work without it:

| Command | Program | Why there |
|---|---|---|
| serve, `migrate`, `kervan routes`, `openapi`, `search`, `inspect`, `mcp` | your app's binary (`cargo run -- ..`) | they need your routes, hooks or migration folder |
| `new`, `llm`, `schema pull`, `schema check`, `migrate new`, `relations suggest` | `kervan` (crate `kervan-cli`) | they run before the app compiles, or when it does not |

`kervan::cli::run(db, "migrations", |db| my_api::build(config, db, state)).await` handles the
app binary's arguments in one place (the `kervan new` skeleton ends its `main` with it): no
argument or `serve` serves; `migrate [status | revert]` runs before the app is built;
`kervan ..` goes to `BuiltApp::run`; `help` prints the list. Anything else is an error, so a
mistyped command never starts a server. `app.run()` alone still works, without `migrate`.

---

## Testing

Integration tests should build the same app `main` builds:

```rust
let app = my_api::build(AppConfig::default(), db, state)?;
let client = app.test_client();      // in-process, no port
let r = client.post("/api/users", json!({ "email": "a@b.co", "name": "Ada" })).await;
assert_eq!(r.status, 201);           // r.body: Value, r.text, r.headers, r.steps() (needs steps_header)

let admin = client.with_header("authorization", "Bearer test-token");   // a client that always sends it
assert_eq!(admin.delete("/api/users/1").await.status, 204);
client.patch(path, json!({..})).await;                                   // get, post, put, patch, delete
client.delete_json("/api/posts/bulk", json!({ "ids": [1, 2] })).await;   // a DELETE with a JSON body
client.send_form(Method::POST, "/api/users", "name=Ada&age=36").await;   // urlencoded body
client.from_peer("10.0.0.1").with_header("x-forwarded-for", "198.51.100.7");   // as if from that TCP address
client.mcp_call("/api/mcp/reader", "get_api_tags_id", json!({ "id": 1 })).await;   // r.body["result"] or ["error"]
client.mcp_request("/api/mcp/reader", "tools/list", json!({})).await;              // any MCP method
```

- Keep the integration tests in one test binary: `tests/integration/main.rs` declares every test
  file as a module (`mod users;`). Each top-level `tests/*.rs` file is a binary of its own that
  links the whole app again, which costs build time and disk.
- Run every integration test on both SQLite and Postgres. `golden/tests/integration/common/mod.rs` has the
  pattern: a fresh schema per test, with `KERVAN_TEST_POSTGRES_URL` and `KERVAN_SKIP_POSTGRES=1`.
  With the `mysql` feature and `KERVAN_TEST_MYSQL_URL`, a fresh MySQL database per test as well.
- Events run on their own tasks, so poll for their effects (see `eventually`).
- Search: give the app a `MemoryEngine` (`api.search_engine_shared(engine.clone())` keeps a
  handle to inspect it: `engine.ids(&INDEX)`, `engine.document(&INDEX, &id)`,
  `engine.set_available(false)`), and call `app.search_settled().await` after writes, before
  searching: sync runs in the background.
- `kervan::serde_json::json!` is re-exported, so you need no separate `serde_json` dependency.

---

## Not implemented yet (do not use; they do not exist)

These are planned but not built:

- **Search:** a durable sync queue (an outbox), and engines other than OpenSearch built in (implement `SearchEngine` yourself).

- **Nested writes:** on `update` / `patch` (`replace`, `upsert`, `sync` modes), deeper than one
  level, and `.input::<T>()` for typed body keys that are not columns. Only `insert().nested(..)`
  exists ([llm/nested-writes.md](llm/nested-writes.md)).

- **Auth:** OAuth / social sign-in (sign in with another provider), two-factor codes, passkeys.
  Sign-in with a password, sessions, tokens, JWT and API keys are built in ([llm/auth.md](llm/auth.md)).

---

## Common mistakes

| Mistake | What happens | Fix |
|---|---|---|
| `users.paginate(..).before_insert(f)` | compile error: no such method | use that endpoint's slots ("Builder methods" in [llm/resources.md](llm/resources.md)) |
| an `AfterInsert` hook on `.before_insert(..)` | compile error: expected `BeforeInsert` | match the slot's context type ("Slots and context types" in [llm/hooks.md](llm/hooks.md)) |
| a hook that returns `TaskResult`, or an event that returns `HookResult` | compile error | hooks return `HookResult<C>`, events return `TaskResult` |
| closure without a type: `.before_insert(\|ctx\| ..)` | `type annotations needed` | write a named `async fn` |
| `.transaction()` not found | trait not in scope | `use kervan::prelude::*;` |
| a write rule ("only the owner edits") in a `before_update` hook or a custom route | bulk_patch, patch or a new endpoint skips it | a policy ("Policies" in [llm/access.md](llm/access.md)): it runs on every endpoint that writes the table |
| hiding rows with a policy | the rows still show in lists, counts and includes | a row scope ("Row scopes" in [llm/access.md](llm/access.md)); a policy answers writes only |
| `ctx.actor()` with a `Policy<_, Caller>` but no `api.actor(..)` | `KERVAN-E112` at startup | `api.actor(load_caller)` once in `build()` |
| `.fillable(..)` not found in a preset | `impl Endpoint` has no body methods | take `&mut impl WriteEndpoint` |
| a relation to a shared table (`target_type`, `target_id`) without `.where_eq` | includes, filters and writes mix the owners' rows | `Relation::has_many(..).where_eq(TARGET_TYPE, "posts")` ("Relations" in [llm/relations.md](llm/relations.md)) |
| `users.insert()` written twice | `KERVAN-E030` at startup | one statement per endpoint; append settings in that statement |
| `paginate()` with no argument | compile error | `paginate(PAGINATE_DEFAULTS)` ("Pagination" in [llm/queries.md](llm/queries.md)) |
| `const RULES: Rules = ..` | compile error: not const | `fn validation() -> Rules` |
| `.where_eq(OTHER_TABLE_COLUMN, ..)` or a value of the wrong type | `KERVAN-E024` at startup | a column of this table, a value of its type |
| `api.route(route::get("/x"));` without `.handler(..)` | `KERVAN-E035` at startup | finish the statement with `.handler(f)` |
| `ctx.state.mailr` | compile error: no field | use the `AppState` field name |
| `ctx.req.extension::<AuthUser>().unwrap()` | a 500 (panic) when the middleware is not on the route; rule 6 forbids `unwrap` | `.ok_or_else(\|\| ApiError::unauthorized(..))?` |
| `token == expected` for a secret | timing leak | constant-time comparison |
| hashing passwords or storing tokens by hand in a hook | easy to get wrong (salts, timing, storing raw tokens) | `api.auth(..)` routes, or `auth::password::hash` / `auth::token::digest` ([llm/auth.md](llm/auth.md)) |
| `users.patch().fillable([PASSWORD_HASH])` | `KERVAN-E076` at startup | passwords change through `password_change()` / `password_reset()` |
| `auth::required("Auth")` with another spelling than `api.auth("auth", ..)` | `KERVAN-E071` at startup | the same name |
| a pivot table published as a resource, the client keeping pivot ids to unlink | the client must find the pivot row's id first; two requests race | `.through(RELATION)` with `attach` / `detach` / `sync` ("Many-to-many" in [llm/relations.md](llm/relations.md)) |
| "Kervan has no has_many", or a hand-written query in an `after_query` hook to add child rows | it exists: the hand-written query is N+1 and skips the child's scope and soft delete | `Relation::has_many(..)` and `.include_spec(Include::new(..).limit(n))` ("Relations" in [llm/relations.md](llm/relations.md)) |
| `?with=tags` on a through include without `.limit(n)` | `KERVAN-E054` at startup | `.limit(n)` or `.unlimited("why")` |
| a session cookie guard without `.trusted_origins([..])` | `KERVAN-E072` at startup | your web app's origins, or `.csrf_disabled("why")` |
| the same "only your own rows" `before_query` hook on every endpoint | one endpoint forgotten (patch, an include, search) leaks rows | `api.scope(&TABLE, f)` once ("Row scopes" in [llm/access.md](llm/access.md)) |
| `api.scope(..)` and a `.where_eq(OWNER, ..)` in `before_insert` forgotten | a scope never touches inserts: the client picks the owner | set the owner in `before_insert` from the session |
| `ctx.req.extension::<CurrentUser>()` in a scope on a route without the middleware | the scope sees no user | put the middleware on the resource (`resource.middleware(..)`), and answer `None` with a 401 or `Scope::none()` |
| an app behind nginx, a load balancer or Cloudflare with the default `client_ip` | every client shares the proxy's address: one rate limit bucket | `ClientIp::forwarded_for([..])` or `ClientIp::cloudflare()` |
| reading `X-Forwarded-For` by hand (`req.header(..)`) for a limit or a log | a client writes any address there | `req.client_ip()` with `AppConfig::client_ip` set |
| a loop of 100 `POST /users` from the client for an import | 100 requests, half may succeed, rate limits hit | `users.bulk_insert().max_items(100)` ([llm/bulk.md](llm/bulk.md)) |
| `bulk_delete()` without `.max_items(n)` | `KERVAN-E107` at startup | `.max_items(n)` or `.unlimited("why")` |
| listing rows, then sending their ids to `bulk_delete` to delete "every read notification" | two requests, rows change in between | `delete_where().filter(..).require_filter()` ([llm/bulk.md](llm/bulk.md)) |
| `delete_where()` with only `.filter(..)` | `KERVAN-E116` at startup: no `q` would reach every row | add `.require_filter()` or a `.where_eq(..)` |
| `bulk_force_delete()` on a resource without `soft_delete` | `KERVAN-E013` at startup | `bulk_delete()` already deletes for real there |
| mail in `after_insert_event` | sent even when the request rolls back | `after_commit_event` |
| rule on a non-fillable column | `KERVAN-E011` at startup | add it to fillable or drop the rule |
| editing `src/schema/*` | overwritten, or `kervan schema check` fails | change the migration, then `kervan schema pull` |
| `timestamp` (no tz) in Postgres | `kervan schema pull` refuses it | use `TIMESTAMPTZ` |
| `DATETIME` without `(6)` on MySQL | microseconds are rounded away; the response shows the stored value | `DATETIME(6)` |
| `mysql://` URL without the `mysql` feature | `Database::connect` fails and names the feature | `kervan = { .., features = ["mysql"] }` |
