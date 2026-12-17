+++
title = "Introduction"
description = "A Rust framework for REST APIs over a database, built so that the code an agent writes stays short enough for a person to review."
+++

Kervan is a Rust framework for REST APIs over a database, built so that the code an agent
writes stays short enough for a person to review. Every endpoint is one statement in your code,
the compiler and the startup checks reject what does not make sense, and any route can tell you,
step by step, what it does.

> [!WARNING] Early MVP
> Kervan is not ready for production. The API will change until 0.1, and
> it has had no security audit. See [Status](../08-about/01-status.md).

## Why Kervan

Agents now write much of the code in many teams, and they write it faster than anyone can read
it. A person still approves each change. The slow part is no longer writing an endpoint; it is
knowing that the endpoint does what it should.

Two things make that hard:

- **Code that is long.** A list endpoint written by hand, with filters, sorting, pages,
  validation and errors, is a few hundred lines. The reviewer must check each one.
- **Code that hides what runs.** Conventions, magic folders and reflection run behaviour that
  the diff does not show. The code you read is not the code that runs.

Kervan keeps the reading short and complete:

- **Readable.** One statement per endpoint. Business rules are named functions. No macros in your
  code. `--explain` prints the steps a route runs, and a test keeps that list true.
- **Fails early.** A typo in a column name does not compile. A configuration that cannot work
  stops the app at startup, with every problem listed at once.
- **Closed by default.** A route exists only if a statement adds it. Clients filter, sort and
  include only what an endpoint opened. Every value is converted to its column type before SQL
  runs, and no error repeats what a client sent.

Kervan is not the right tool for every API. [When to use Kervan](02-when-to-use-kervan.md)
compares it with Supabase, PostgREST, Hasura, plain axum, Loco and Laravel, and says when we would
pick each.

## A resource

This is the `users` table of the golden project, the reference app in the repository. The
resource is a variable, and every endpoint is one statement on it:

```rust golden=src/tables/users.rs#users_resource
```

It adds six endpoints under `/api/users`: sign-up, a paginated list, show, update, patch and
delete. The field list and the rules at the top are shared by the endpoints that need them.

The declaration says _what_ the API offers. The business rules, like "an email must be
unique", live in [hooks](../03-business-logic/01-hooks-and-events.md), which are plain async
functions.

## Ask a route what it does

Every route can print the exact steps it runs:

```text title=terminal
$ cargo run -- kervan routes --explain "POST /api/users"

POST /api/users  users · insert → kervan::handlers::insert
  table        users (pk: id, bigint)
  transaction  yes
  steps
     1  ▸ middleware golden::middlewares::limit_signups
     2  transaction.open
     3  form.fillable           name, age, email
     4  form.validate           name: required, min(2), max(50) · age: integer, between(13, 130) · email: required, email, max(255) · column types
     5  form.timestamps         created_at, updated_at
     6  ▸ before_insert golden::tables::users::normalize_email
     7  ▸ before_insert golden::tables::users::email_must_be_unique
     8  action.insert           INSERT .. RETURNING *
     9  transaction.commit
    10  ▸ after_commit event golden::tables::users::send_welcome_email
```

This output is not hand-written documentation that can go stale. A test checks, on every
endpoint type, that the steps it prints are exactly the steps a real request runs.

## Next steps

- Read [when to use Kervan](02-when-to-use-kervan.md), and when not to.
- [Install Kervan](03-installation.md) and create your first project.
- Learn how [resources and endpoints](../02-core-concepts/01-resources-and-endpoints.md) are
  declared.
- Put your business rules in [hooks and events](../03-business-logic/01-hooks-and-events.md).
