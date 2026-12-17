+++
title = "Hooks and events"
description = "The declaration says what the API offers. Hooks say how the business behaves: plain async functions that run at a named step of an endpoint."
+++

A **hook** is a plain async function that Kervan awaits at a step of an endpoint, called a
slot. It can change the request's data or stop the request. An **event** starts at its slot and
is not awaited.

## Signatures

Hooks and events are named functions, never closures, so they show up by name in `--explain`
and you can unit test them. A hook returns its context, changed or not, or an error that stops
the request.

```rust golden=src/tables/users.rs#normalize_email
```

```rust golden=src/tables/users.rs#email_must_be_unique
```

An event returns a `TaskResult`. It gets a copy of the context, and its `db` is the connection
pool, never the request's transaction:

```rust golden=src/tables/users.rs#send_welcome_email
```

You attach them on the [endpoint](../02-core-concepts/01-resources-and-endpoints.md), in the order
they should run:

```rust
users
    .insert()
    .before_insert(normalize_email)
    .before_insert(email_must_be_unique)
    .after_commit_event(send_welcome_email);
```

A hook method has the slot's name (`.before_insert(f)`). An event adds `_event`
(`.before_insert_event(f)`), so a reader can tell at a glance which ones can stop the request.

## Hooks, events and commit events

| Kind | Method | Runs | Can stop the request | When the request is rolled back |
|---|---|---|---|---|
| Hook | `.before_insert(f)` | at its slot, awaited | yes, by returning `Err` | – |
| Event | `.before_insert_event(f)` | starts at its slot | no | it still ran |
| Commit event | `.after_commit_event(f)` | after a successful commit | no | it never runs |

> [!IMPORTANT] Rule
> Anything that cannot be undone, such as mail, SMS, a webhook or a payment, goes in
> `after_commit_event`. A plain `*_event` is for logs and metrics only.

Entries in a slot run in the order you add them. If a hook fails, the later hooks and events in
that slot do not start. Errors and panics inside an event are logged and never reach the client.

> [!WARNING]
> Events live in memory, so a crash can lose one. Work that must survive a crash needs an outbox
> table, which Kervan does not provide.

## Slots and context types

Each slot gets a context type with the fields that exist at that point of the request. Every
context also has `req`, `db`, `state` and `endpoint`.

| Endpoint | Slot | Context | Extra fields |
|---|---|---|---|
| paginate, cursor_paginate, list_all, search | `before_query` | `ListQuery` | `query`, `page`, `conditions` |
| paginate, search | `after_query` | `PageResult` | `conditions`, `result` |
| cursor_paginate | `after_query` | `CursorResult` | `conditions`, `result` |
| list_all | `after_query` | `AllResult` | `conditions`, `result` |
| show | `before_query` / `after_query` | `ShowQuery` / `ShowResult` | `query`, `conditions` / `conditions`, `item` |
| update, patch, delete, force_delete | `before_query` / `after_query` | `ItemQuery` / `FoundItem` | `query` / `query`, `item` |
| insert | `before_insert` / `after_insert` | `BeforeInsert` / `AfterInsert` | `form`, `nested_rows(name)`, `nested_keys(name)` / `form`, `item`, `nested(name)` |
| upsert | `before_upsert` / `after_upsert` | `BeforeInsert` / `AfterInsert` | `form` / `form`, `item` |
| update | `before_update` / `after_update` | `BeforeUpdate` / `AfterUpdate` | `item`, `form` (+ `nested_rows(name)` / `nested(name)`, `removed(name)` with nested writes) |
| patch | `before_patch` / `after_patch` | `BeforeUpdate` / `AfterUpdate` | `item`, `form` (nested as update) |
| a `.nested(..)` relation | `.input` / `.before_each` / `.before_write`, `.after_write`, `.before_remove` | `NestedInput` / `NestedRow` / `NestedRows` | `body`, `parent` / `index`, `parent`, `row` / `parent`, `rows`: see [nested writes](../02-core-concepts/12-nested-writes.md#server-values-and-row-hooks) |
| delete, force_delete | `before_delete` / `after_delete` | `BeforeDelete` / `AfterDelete` | `item` |
| bulk_insert | `before_insert` / `after_insert`, once per item | `BeforeInsert` / `AfterInsert` | as insert; `req.body()` is the item |
| bulk_patch | `before_patch` / `after_patch`, once per row | `BeforeUpdate` / `AfterUpdate` | as patch; `item` is that row as stored |
| bulk_delete, bulk_force_delete | `before_delete` / `after_delete`, once per row | `BeforeDelete` / `AfterDelete` | `item` |
| attach, detach, sync | `before_link` | `BeforeLink` | `parent`, `linked`, `attach`, `detach`; `.set(col, v)` for pivot columns |
| attach, detach, sync | `after_link` | `AfterLink` | `parent`, `attached`, `detached` |

The [bulk endpoints](../02-core-concepts/11-bulk-operations.md) take the same context types as
their single-row forms, so one hook function serves both:
`users.insert().before_insert(normalize_email)` and `users.bulk_insert().before_insert(normalize_email)`.
It runs once per item, after every item passed validation; an `Err` from any item rolls the whole
request back. `after_commit_event` runs once per written row.

A hook attached to the wrong slot does not compile: `.before_insert(..)` only accepts a function
that takes a `BeforeInsert`.

## What a hook returns

| Return | Response | Transaction |
|---|---|---|
| `Ok(ctx)` | the request continues | – |
| `Err(ApiError::bad_request(code, message).into())` | that status and `{"code", "message", "params"}` | rolled back |
| `Err(Halt::respond(response))` | exactly that response | committed if the status is below 400 |
| a database error, `Halt::internal(..)` or a panic | `500`, the details are logged | rolled back |

## Hooks and policies

A rule about who may write ("only the owner edits") belongs in a
[policy](10-actor-and-policies.md), not in a `before_update` hook: the policy runs on every
endpoint that writes the table, bulk ones included, and clients can ask it ahead with `.can`.
Hooks are for what happens around the write: defaults, side effects, calls to other services.

## Unit-testing a hook

A hook is a plain function, so you test it without HTTP and without a database. Every context
type has a `test(..)` constructor:

```rust golden=src/tables/users.rs#hook_unit_test
```

The database connects only if the hook runs a query.

## Typed rows

Hooks read fields from `ctx.item` and `ctx.form`, which are `Record`s. With a `[structs]` section
in `kervan.toml`, `kervan schema pull` also writes a typed struct per table, and a hook reads the
whole row at once. The `send_welcome_email` event above does that:

```rust
let user: User = ctx.item.read()?;   // id: i64, email: String, age: Option<i32>, ..
```

The struct name is written in `kervan.toml` (`users = "User"`): Kervan does not guess singular
forms. A form struct (`UserForm`) has every field as `Option`, so `ctx.form.read()?` tells what
was sent, and `ctx.form.write(&UserForm { .. })` changes it.
