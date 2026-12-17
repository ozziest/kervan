+++
title = "Transactions"
description = "Run an endpoint in one transaction: commit on success, roll back on any error."
+++

By default every statement of a request is final on its own. When a hook fails after the
`INSERT`, the row stays. `.transaction()` makes the whole request one unit.

```rust golden=src/shared.rs#write
```

## What it does

The transaction opens after the middlewares, before the handler. Then:

- A response below `400` commits.
- Anything else rolls back: an `ApiError` from a hook, a validation error, `Halt::internal`, a
  database error, a panic.

Inside the transaction, `ctx.db` in hooks **is** the transaction, so a hook sees the request's
own writes before they are committed, and its writes roll back with them.

The golden sign-up uses it, so a failing hook after the insert never leaves half a user behind:

```rust
users.insert().transaction() /* .. */ .before_insert(email_must_be_unique);
```

## Events and the commit

A hook runs inside the transaction. An event starts at its slot on its own task, and nothing
waits for it:

| | Runs | When the request rolls back |
|---|---|---|
| hook (`before_*`, `after_*`) | inside the transaction | its writes roll back too |
| event (`before_*_event`, `after_*_event`) | at its slot, on its own task | it has already started |
| commit event (`after_commit_event`) | after a successful commit | it never runs |

Anything that cannot be undone, such as a mail, a payment or a call to another service, belongs in
`after_commit_event`. See [hooks and events](01-hooks-and-events.md).

## Rules

- Middlewares get the connection pool, never the transaction: a request they refuse never opens
  one.
- Never move `ctx.db` into `tokio::spawn`. Once the request ends, that handle fails loudly. Use
  an event instead.
- Raw SQL in a hook runs in the request's transaction when there is one.
- A [custom route](07-custom-routes.md) can be a transaction too: `.transaction().handler(f)`.
- The [bulk endpoints](../02-core-concepts/11-bulk-operations.md) (`bulk_insert`, `bulk_patch`,
  `bulk_delete`, `bulk_force_delete`), `attach` and `sync` are always one transaction, without `.transaction()`: all
  their rows are written, or none.
- So is an insert, update or patch with [nested writes](../02-core-concepts/12-nested-writes.md)
  (and a `put_nested` route): the row and its related rows are written, or removed, together, or
  not at all. An error in a row hook (`before_each`, `before_remove`, …) rolls back everything.
- On MySQL, writes that read the row back after writing it, such as an insert, always use a short
  transaction of their own when the endpoint has none.
