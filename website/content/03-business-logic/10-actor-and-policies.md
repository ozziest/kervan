+++
title = "Actor and policies"
description = "Say once, per table, who may create, change and delete which rows and columns. Every endpoint that writes the table asks it."
+++

[Row scopes](09-row-scopes.md) decide which rows a client may **see**. A policy decides what a
client may **change** among them: "a user edits only their own profile", "only admins publish a
post", "an organizer deletes their own events". Written as a hook, such a rule has to be repeated
on update, patch, delete and every bulk endpoint, and one forgotten endpoint lets anyone write. A
policy is written once, per table, and Kervan runs it on every endpoint that writes the table.

A policy needs to know who is asking. That is the **actor**.

## The actor: who is asking

The actor is your own struct, made by your own function, once per request. Kervan does not guess
roles, tables or columns: the function reads what your [authentication](05-authentication.md)
stored and returns what your rules need. In the example app it is the signed-in user's id and
whether the request carries the admin token:

```rust golden=src/auth.rs#actor
```

One line in `build()` connects it:

```rust
api.actor(auth::load_caller);
```

The function returns `Ok(Some(actor))` for a known caller, `Ok(None)` for a visitor, or an error
that stops the request (for example a suspended account). It runs after the route's middlewares,
so what `auth::optional("auth")` stored is there, and before the transaction opens. It runs on
every route, custom routes included, but not on a cached response. `--explain` shows it as
`> actor load_caller`.

Anywhere you have the request, read it back with `ctx.req.actor::<Caller>()` (`None` for a
visitor) or `ctx.req.require_actor::<Caller>()?` (a `401` for a visitor). The actor needs no table
in the database.

Short names for the context types keep rule signatures readable:

```rust golden=src/app.rs#policy_aliases
```

## Writing a policy

A policy is a list of rules for one table. A rule is an `async fn` that gets the context and says
yes (`Ok(())`) or no (an error). In the example app, anyone may sign up, a user may change only
their own row (an admin any row), and the delete endpoint is guarded by its middleware:

```rust golden=src/tables/users.rs#users_policy
```

It is connected in the table's file, next to the scope:

```rust
api.policy(policy());
```

| Rule | Runs on | `ctx.item` | `ctx.form` |
|---|---|---|---|
| `.create(f)` | insert, bulk_insert (each item) | none | the fields sent |
| `.update(f)` | update, patch, bulk_patch (each row) | the stored row | the fields sent |
| `.delete(f)` | delete, force_delete, bulk_delete, bulk_force_delete (each row) | the stored row | empty |
| `.write_column(C, f)` | create and update, only when `C` is sent | as above | as above |

The context has `req`, `db`, `state`, `action`, `item`, `form` and, in a column rule, `column`.
`ctx.actor()?` gives the actor or a `401`; `ctx.actor_opt()` gives an `Option`. `ctx.item()?` is
the stored row. `ctx.after()` is the row as it will be: the stored row with the form on top.

Several rules for one action run in order, and every one must pass. `Policy::allow` lets
everyone through and `Policy::never` no one: write them, so the policy says what it means.

## Columns

Some fields need their own rule. In the example app any author may edit a post, but only admins
may set `published`:

```rust golden=src/tables/posts.rs#posts_policy
```

A column rule runs only when the request sends that column, after the action's rules. A patch
that does not touch `published` does not ask it.

## The answer

| You return | The client gets |
|---|---|
| `Ok(())` | the write goes on |
| `Err(Deny::because("user.not_self").into())` | `403 authorization.denied`, with `params.reason`, `params.action` and, for a column rule, `params.column` |
| `Err(Deny::hidden().into())` | `404 item.not_found`, the same answer as a row outside the scope, for a row whose existence must stay secret |
| any other error | that error, as it is |

```json
{"error": {"code": "authorization.denied", "message": "You are not allowed to do this.",
  "params": {"reason": "user.not_self", "action": "update"}}}
```

`.note("why")` on a `Deny` writes the text to the log and the inspector, never to the client.

## Where it runs

The row is found first: outside the scope is `404`, an old `If-Match` is `412`. Then the
fillable fields are taken from the body, then **the policy** runs (`403`), then validation
(`400`). A client that may not write learns nothing about which fields were wrong. On a delete it
runs after `after_query` and before `before_delete`.

[Bulk endpoints](../02-core-concepts/11-bulk-operations.md) ask the policy for every row before
any validation or write. One refusal writes nothing; the error names the row with `params.id`
(bulk_patch, bulk_delete) or `params.item` (bulk_insert).

An insert with [nested writes](../02-core-concepts/12-nested-writes.md) also runs, for each new
related row, the `create` rules of **that row's table**, on that row's fields, right after the
row's own policy and before validation. `.skip_policy(..)` on the endpoint does not skip them: it
covers the endpoint's own table only. A related table whose policy has no `create` rule, or a
nested through relation whose pivot table has a policy, stops the app at startup
(`KERVAN-E109`). Linking an existing row asks no policy: nothing is written to its table.

An update or patch with nested writes asks the same `create` rules for new related rows. When a
mode removes stored rows (`.replace()`, `.sync()`), each removed has_many row runs its table's
`delete` rules, and each row `.sync()` updates runs its `update` rules. A related table with a
policy that lacks those rules stops the app at startup (`KERVAN-E109`).

`--explain` lists each rule as `▸ authorize self_or_admin`.

## Asking before a click: `.can`

A web app wants to hide the edit button when the user may not edit. A read endpoint with
`.can([..])` adds the policy's answer to every row:

```rust
users.show().can([Action::Update]);
```

```json
{"id": 7, "name": "Ada", "_can": {"update": true}}
```

Only the action rules run (there is no form, so no column rules). A `401`, `403` or `404` from a
rule is `false`; any other error stops the request. The answer is computed on the stored row and
is kept even when a view or `?fields=` drops other fields. It costs one run per row and action, so
put it on the pages that show the buttons. The [OpenAPI document](../05-api-and-clients/01-openapi-and-docs-ui.md)
has `_can`, so the [JS client](../05-api-and-clients/05-js-client.md) types have it too.

## Endpoints without a policy

A table with a policy must have a rule for every write it serves. An endpoint that should run
without one says why:

```rust
users.bulk_delete().skip_policy("admin tool, guarded by is_admin");
```

`upsert` and link endpoints (`attach`, `detach`, `sync`) do not run policies yet. On a table with
a policy they need `.skip_policy(..)`; put the guard in `before_upsert`, `before_link` or a
middleware.

[Custom routes](07-custom-routes.md) run no built-in step, so call the policy yourself before
you write:

```rust
policy()
    .check(ctx.req.clone(), ctx.db.clone(), ctx.state.clone(), Action::Update, Some(&row), &form)
    .await?;
```

The same call works outside a request, in a job or a test, with
`Request::test().with_actor(caller)`.

## What a policy is not

- **Not a visibility rule.** A row the client may not see belongs in the scope, which also hides
  it from lists, counts and includes. A read never asks the policy, except for `.can`.
- **Not a validation.** "`end_at` after `start_at`" is a [rule](02-validation.md). "Only admins
  set `published`" is a policy.

## Checks

Startup refuses these mistakes:

| Code | Mistake |
|---|---|
| `KERVAN-E109` | a write endpoint whose action the policy has no rule for, or an `upsert` or link endpoint on a table with a policy, without `.skip_policy(..)` |
| `KERVAN-E110` | `write_column` with a column of another table |
| `KERVAN-E111` | `write_column` on a column no endpoint has in its `fillable` |
| `KERVAN-E112` | two `api.actor(..)` calls, a policy that needs an actor with none loaded, or a policy whose actor type is not the loader's |
| `KERVAN-E113` | two policies for one table; `.skip_policy(..)` on an endpoint that writes nothing, on a table without a policy, or with an empty reason |
| `KERVAN-E114` | `.can(..)` without a policy, or for an action with no rule |
