# Row scopes, the actor and policies

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

## Row scopes: `api.scope(table, f)`

Who sees which rows of a table is written once, as one `async fn` per table:

```rust golden=src/tables/posts.rs#visible_posts
/// Who sees which posts, written once for the table: an admin sees every post; a signed-in user
/// sees published posts OR their own drafts; a visitor only published ones. Kervan adds it to
/// every query it makes for a client on `posts`: both lists, search, show, update, patch,
/// delete, and `?with=posts` on a user. Someone else's draft is a 404. Inserts are not touched.
/// `middlewares::notice_admin` put the `Admin` mark on the request and `auth::optional("auth")`
/// the signed-in user; without them (a route that forgot one) the caller is a visitor.
pub async fn visible_posts(ctx: ScopeCtx) -> ScopeResult {
    if ctx.req.extension::<Admin>().is_some() {
        return Ok(Scope::all());
    }
    let published = Scope::where_eq(PUBLISHED, true);
    match ctx.req.extension::<Authenticated>() {
        // published = true OR user_id = <me>: one condition, in the same SQL statement
        Some(me) => Ok(published.or(Scope::where_eq(USER_ID, me.user_id.clone()))),
        None => Ok(published),
    }
}
```

```rust golden=src/tables/posts.rs#posts_scope
api.scope(&TABLE, visible_posts); // every query on `posts` below, and in other files, gets it
```

- **Where it applies:** every query Kervan makes for a client on that table: paginate,
  cursor_paginate, list_all, show, update, patch, delete, force_delete, bulk_*, link, search
  (database and engine), includes of that table (`?with=..`), `has_many`/`through` filters of
  `?q=` into that table, and the parent check of a nested route (`/users/{user_id}/posts` is a
  404 when the user row is outside the users scope). A row outside it is a 404, as if it did not
  exist; lists and `total` leave it out.
- **Where it does not:** inserts and upserts (write the owner in `before_insert`; an upsert needs
  `.unscoped("why")`, `KERVAN-E084`), and your own queries: hooks, custom routes, jobs, seeds and
  commands that use `ctx.db` or the database are application code and get no scope.
- `ScopeCtx` has `req`, `db`, `state` and `table`. Read who is asking from the request, where your
  auth middleware put it (`auth::optional("auth")` on a route visitors also use).
- **The scope is part of the query it narrows**: `WHERE <endpoint conditions> AND (<scope>)`, one
  statement. It runs no query of its own. Only what the function itself reads with `ctx.db` is
  an extra round trip, and `where_in_select` makes that unnecessary.
- It is added **after** the `before_query` hooks, so no hook can remove it (a hook that replaces
  `ctx.query` still gets it). The client's `?q=` cannot widen it either.
- `--explain` shows it as `▸ scope <function path>` (`x-kervan-steps` records `> scope <function path>`).
- One per table (`KERVAN-E083`). A cached endpoint that reads a scoped table needs a cache scope
  that tells callers apart (`KERVAN-E085`).
- MCP tools run the same handlers, so the same scope applies.

**A scope is a condition tree**, as wide as a client's `?q=` (every operator, AND/OR at any
depth) plus `where_in_select`, which `?q=` does not have:

| Builder | SQL |
|---|---|
| `Scope::all()` / `Scope::none()` | no condition / `1 = 0` |
| `where_eq(c, v)` / `where_ne(c, v)` | `c = v` / `c <> v` (`null`: `IS NULL` / `IS NOT NULL`) |
| `where_gt`, `where_gte`, `where_lt`, `where_lte` `(c, v)` | `>`, `>=`, `<`, `<=` |
| `where_between(c, a, b)` / `where_not_between(..)` | `c [NOT] BETWEEN a AND b` |
| `where_in(c, vs)` / `where_not_in(c, vs)` | `c [NOT] IN (..)`; empty: `none()` / `all()` |
| `where_null(c)` / `where_not_null(c)` | `c IS [NOT] NULL` |
| `where_like(c, p)` / `where_not_like(..)` | `LIKE`, text columns; only `*` is a wildcard (as in `?q=`) |
| `where_ilike(c, p)` / `where_not_ilike(..)` | case-insensitive; PostgreSQL and MySQL |
| `where_in_select(c, select, filter)` | `c IN (SELECT select FROM <select's table> WHERE filter)` |
| `where_not_in_select(c, select, filter)` | `c NOT IN (SELECT .. WHERE select IS NOT NULL AND filter)` |
| `Scope::fixed(RELATION)` | the relation's fixed conditions ("Relations" in [relations.md](relations.md)), `all()` without any: `Scope::where_in_select(activities::ID, audiences::TARGET_ID, Scope::fixed(AUDIENCES).and_in(audiences::DEPARTMENT_ID, ids))`. All conditions, on whichever table: a `through` with both `.where_eq` and `.pivot_where_eq` spans two tables |
| `a.and(b)`, `Scope::every([..])` | `a AND b`; an empty list is `all()` |
| `a.or(b)`, `Scope::any([..])` | `a OR b`; an empty list is `none()` |
| `.and_eq(c, v)`, `.and_in(c, vs)` | shorthands for `.and(where_eq(..))`, `.and(where_in(..))` |

```rust
/// My own shifts, OR every shift of a department I manage. One SQL statement:
/// shifts.employee_id = 7 OR shifts.department_id IN
///   (SELECT departments.id FROM departments WHERE departments.manager_id = 7)
async fn visible_shifts(ctx: ScopeCtx<AppState>) -> ScopeResult {
    let me = auth::caller(&ctx.req)?.user_id_i64()?;
    Ok(Scope::any([
        Scope::where_eq(shifts::EMPLOYEE_ID, me),
        Scope::where_in_select(shifts::DEPARTMENT_ID, departments::ID, Scope::where_eq(departments::MANAGER_ID, me)),
    ]))
}
```

- `none()` and `all()` fold away: `x.or(all())` is `all()`, `x.and(none())` is `none()`,
  `any([none(), x])` is `x`. A group of the same connector opens up (`(a AND b) AND c` is one
  group of three).
- **`where_in_select`** reads another table inside the same statement. Its `filter` is a scope on
  `select`'s table, any depth, and may hold another `where_in_select` (a chain of tables). That
  table's own row scope and soft delete are **not** added (nothing is added that you did not
  write): write `Scope::where_null(departments::DELETED_AT)` in `filter` when it matters.
  `filter = none()` makes `where_in_select` `none()` and `where_not_in_select` `all()`.
  `where_not_in_select` adds `select IS NOT NULL` to the inner query, since one `NULL` there
  would make SQL's `NOT IN` let no row through.
- `where_ne`, `where_not_in`, `where_not_like` do not let a `NULL` row through (SQL's rule, the
  same as `?q=`'s `$not`). Add `.or(Scope::where_null(c))` for those rows.
- Columns and values are checked when the scope is applied; a mistake is a **500 that names it**:
  a column of another table (in `filter`: not of `select`'s table), a value that does not fit
  its column, `null` in `where_gt`/`lte`/`between`/`like` or in a `where_not_in` list (SQL
  would match nothing; use `where_null`/`where_not_null`), LIKE on a column that is not text,
  ILIKE on SQLite, `>`/`<`/`between` on a NUMERIC column on SQLite (it compares text), and the
  two sides of `where_in_select` holding different kinds of value (integers with integers, text
  with text, else the same type).
- **Search endpoints:** the engine gets the same tree (AND/OR groups, every operator but LIKE).
  Every column the tree names on the scoped table must be one of the index's `keys`, of a type
  the engine can match with that operator, or the search is a 500 that names it. An engine cannot
  run SQL, so on search endpoints only, each `where_in_select` is read from the database first
  (one query each) and sent as the list it returned. `Scope::none()` asks the engine nothing.

## The actor: `api.actor(f)`, who is asking

Auth ([auth.md](auth.md)) says which signed-in **user** sent a request. Your rules usually need more: the
person row, their roles, their departments, whether they hold an admin token. That is the
**actor**: your own struct, built by your own function, **once per request**. Kervan keeps it in
the request; policies ("Policies" in this file) read it as `ctx.actor()`, hooks and handlers as
`ctx.req.actor::<A>()`. Nothing is guessed: no table, no column, no role is assumed.

```rust golden=src/auth.rs#actor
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
```

```rust golden=src/app.rs#policy_aliases
/// The actor loader's context, a table's policy and a policy rule's context, with the actor type.
pub type ActorCtx = kervan::policy::ActorCtx<AppState>;
pub type Policy = kervan::policy::Policy<AppState, crate::auth::Caller>;
pub type PolicyCtx = kervan::policy::PolicyCtx<AppState, crate::auth::Caller>;
```

```rust
api.actor(auth::load_caller); // in build(), once
```

- The loader is `async fn(ctx: ActorCtx<S>) -> ActorResult<A>`, `ActorResult<A> = Result<Option<A>, Halt>`.
  `ctx` has `req` (after the route's middlewares: what `auth::optional("auth")` stored is there),
  `db` and `state`.
  - `Ok(Some(actor))`: the request has this actor.
  - `Ok(None)`: a visitor. `ctx.actor()` in a policy is then `401 auth.required`.
  - `Err(..)`: the request stops with that error (a suspended account: `403`).
- When it runs: after the middlewares and the cache lookup (a cache hit loads no actor), before
  the transaction opens. On every route, custom routes included. `--explain` / `x-kervan-steps`
  record `> actor <fn>`.
- Reading it: `ctx.req.actor::<Caller>() -> Option<&Caller>`, `ctx.req.require_actor::<Caller>()`
  (`401` when none). In unit tests: `Request::test().with_actor(caller)`.
- The type is checked at startup, not at each request: a `Policy<_, A>` whose `A` differs from
  what `api.actor(..)` returns, a policy with an actor type and no `api.actor(..)`, or two
  `api.actor(..)` calls are `KERVAN-E112`. A policy that needs no actor uses `Policy<AppState, ()>`.
- The actor needs no database table. Roles can be code (`enum Role { Admin, Editor }`) or rows,
  as your app decides.

## Policies: `api.policy(Policy::new(&TABLE)..)`, who may write what

A row scope ("Row scopes" in this file) says which rows a client may **see** (outside it: `404`). A policy says what a
client may **change** among them (refused: `403`). Written once per table, it runs on **every
endpoint that writes the table**: insert, update, patch, delete, force_delete, bulk_insert,
bulk_patch, bulk_delete, bulk_force_delete, nested resources ("Nested resources" in [resources.md](resources.md)) included. No handler calls
it; none can forget it.

```rust golden=src/tables/users.rs#users_policy
/// Who may write a user row. Sign-up is open (the bulk import has `admin_only`); a user changes
/// their own row and an admin any row; DELETE has the `admin_only` middleware, so its rule lets
/// through whoever reaches it.
pub fn policy() -> Policy {
    Policy::new(&TABLE)
        .create(Policy::allow)
        .update(self_or_admin)
        .delete(Policy::allow)
}

/// The caller's own row, or any row for an admin. A visitor is a 401 (`ctx.actor()?`).
pub async fn self_or_admin(ctx: PolicyCtx) -> PolicyResult {
    let me = ctx.actor()?;
    if me.admin || me.user_id.as_ref() == ctx.item()?.get(ID) {
        return Ok(());
    }
    Err(Deny::because("user.not_self").into())
}
```

```rust golden=src/tables/posts.rs#posts_policy
/// Who may write a post. Anyone may submit one and edit what they can see (the scope already
/// hides other people's drafts); DELETE has `admin_only`. One column has its own rule:
/// `published` is set by admins only, on every endpoint that writes it.
pub fn policy() -> Policy {
    Policy::new(&TABLE)
        .create(Policy::allow)
        .update(Policy::allow)
        .delete(Policy::allow)
        .write_column(PUBLISHED, admins_only)
}

/// Runs only when `published` is in the form: `403` with `params.column = "published"`.
pub async fn admins_only(ctx: PolicyCtx) -> PolicyResult {
    match ctx.actor_opt() {
        Some(me) if me.admin => Ok(()),
        _ => Err(Deny::because("post.publish_admins_only").into()),
    }
}
```

```rust
api.policy(policy()); // in the table's function, next to api.scope(..)
```

| Rule | Runs on | `ctx.item` | `ctx.form` |
|---|---|---|---|
| `.create(f)` | insert, bulk_insert (each item) | `None` | the fillable fields sent |
| `.update(f)` | update, patch, bulk_patch (each row) | the stored row | the fillable fields sent |
| `.delete(f)` | delete, force_delete, bulk_delete, bulk_force_delete (each row) | the stored row | empty |
| `.write_column(C, f)` | create and update, **only when `C` is in the form**, after the action's rules | as above | as above |

- A rule is `async fn(ctx: PolicyCtx<S, A>) -> PolicyResult` (`Result<(), Halt>`), the same shape
  as a hook. `ctx` has `req`, `db`, `state`, `action` (`Action::Create`/`Update`/`Delete`),
  `item`, `form` and `column` (`Some(C)` in a column rule). Helpers: `ctx.actor()?` (`401` for a
  visitor), `ctx.actor_opt()`, `ctx.item()?` (a `500` in a create rule: use `ctx.form`),
  `ctx.after()` (the row as it will be: item with the form on top).
- Several rules for one action run in order; **every one must pass**. There is no "majority" or
  "first answer wins".
- `Policy::allow` lets everyone through, `Policy::never` no one. Write them to say so.
- **The answer:**
  - `Err(Deny::because("user.not_self").into())`: `403 authorization.denied`, `params.reason`
    = your code, plus `params.action` and, for a column rule, `params.column`. Bulk endpoints add
    `params.id` (bulk_patch, bulk_delete) or `params.item` (bulk_insert).
  - `Err(Deny::hidden().into())`: `404 item.not_found` with `params.table`, the same answer as a
    row outside the scope, for a row whose existence the client must not learn.
  - `.note("text")` on either: written to the log (`kervan::policy`, info) and the inspector,
    never to the client.
  - Any other `Halt` you return (`ApiError::new(StatusCode::CONFLICT, ..)`, `401`) is the answer as is.
- **Where in the flow** ("Handler flows" in [resources.md](resources.md)): the row is found first (scope → `404`, `If-Match` → `412`), then
  `form.fillable`, then **the policy** (`403`), then `form.validate` (`400`). A client that may not
  write never learns which fields were wrong. Bulk endpoints ask the policy for **every row
  before any validation or write**: one refusal writes nothing.
- `--explain` lists `▸ authorize <fn>` per rule, and the column rules in its detail.
- **A table with a policy** must have a rule for every write it serves, or the endpoint says why
  it runs without one: `.skip_policy("why")` (an admin tool behind its own middleware).
  `upsert` and link endpoints (`attach`/`detach`/`sync`, whose written table is the pivot) do not
  run policies yet: on a table with a policy they need `.skip_policy("why")` too, and the guard
  goes in `before_upsert` / `before_link` or a middleware (`KERVAN-E109`).
- **Outside a request** (a job, a command, a test): `policy().check(req, db, state, action,
  item, &form).await`. `req` is `Request::test().with_actor(caller)`. The same rules run.
- **Custom routes** run no built-in step, so no policy runs there by itself: call
  `policy().check(ctx.req.clone(), ctx.db.clone(), ctx.state.clone(), Action::Update, Some(&row), &form)`
  before you write.

**`.can([..])`: what the client may do with each row.** A read endpoint (paginate,
cursor_paginate, list_all, show, search) with `.can([Action::Update, Action::Delete])` adds
`"_can": {"update": true, "delete": false}` to every row it returns: the policy's answer for this
caller. A web app shows the edit button from it. Only the action rules run (no form, so no
column rules); a `401`, `403` or `404` from a rule is `false`, any other error stops the request.
It is asked on the row as stored, before the view, and is never hidden by `?fields=` or a view.
Each row costs one run per action: put it on the pages that show the buttons. The OpenAPI row
schema gets `_can`, so the generated client types have it ([client-js.md](client-js.md)). On a table without a policy,
or for an action the policy has no rule for: `KERVAN-E114`.

```rust
users.show().can([Action::Update]); // {"id": 7, .., "_can": {"update": true}}
```

**What a policy is not:**
- not a visibility rule: a row the client may not see belongs in the scope ("Row scopes" in this file), which also
  hides it from lists, counts and includes;
- not a validation: "`end_at` after `start_at`" is a rule (8); "only admins may set
  `published`" is a policy;
- not for reads: a read never asks the policy (except `.can`).

**Build checks:** `KERVAN-E109` (a write the policy has no rule for, or an upsert/link endpoint on
a table with a policy, without `.skip_policy(..)`), `KERVAN-E110` (`write_column` with a column of
another table), `KERVAN-E111` (`write_column` on a column no endpoint has in its `fillable`),
`KERVAN-E112` (actor type), `KERVAN-E113` (two policies for one table; `.skip_policy(..)` on an
endpoint that writes nothing, on a table without a policy, or with an empty reason),
`KERVAN-E114` (`.can(..)`).
