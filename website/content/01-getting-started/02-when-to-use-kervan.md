+++
title = "When to use Kervan"
description = "What Kervan is for, what it is not for, and how it compares with Supabase, PostgREST, Hasura, plain axum, Loco, Laravel, Rails and NestJS."
+++

Kervan is one way to put a REST API in front of a database, and for many projects another tool
fits better. This page says when we would pick Kervan, and when we would not.

## The short answer

| Pick | When |
|---|---|
| **Kervan** | The API is mostly tables with rules around them, the team writes Rust or wants to, and an agent writes much of the code that a person then approves. |
| **Supabase, PostgREST** | You want an API with no application code, on PostgreSQL, and your rules fit in the database. |
| **Hasura** | You want GraphQL over your database, with permissions configured rather than coded. |
| **Plain axum or actix** | Most endpoints are not reads and writes of one table. |
| **Loco** | You want a Rust framework in the style of Rails: generators, conventions, auth and background jobs included. |
| **Laravel, Rails, NestJS, Django REST** | The team works in PHP, Ruby, TypeScript or Python, or needs a mature ecosystem today. |

## What Kervan is built for

Kervan is a good fit when all of these are true:

- **The API follows the tables.** Most endpoints list, show, create, update or delete rows of
  one table, with rules around them: who may call it, which fields a client may set, what is
  validated, what happens before and after a write.
- **The code is reviewed.** Someone reads every change before it ships. Kervan is designed so that
  this reading is short: an endpoint is one statement, `--explain` prints what it runs, and the
  startup checks refuse configurations that cannot work.
- **Rust is acceptable.** You already use Rust, or you want its type checks and its runtime
  without writing every handler by hand.

It fits especially well when an agent writes the first draft. The agent follows one pattern from
the guide for agents ([`LLM.md`](05-guide-for-agents.md)), the compiler rejects methods it invents, and the reviewer reads a few lines per
endpoint instead of a handler.

## Kervan or Supabase and PostgREST

Supabase builds its REST API (the Data API) with PostgREST: tables, views and functions in the
schemas you expose become endpoints, with no application code. Projects created since May 2026
expose a table only after you grant it. Access rules are PostgreSQL grants and row-level security
policies, and logic that does not fit in SQL goes into database functions or Edge Functions
(TypeScript on Deno).

| | Supabase, PostgREST | Kervan |
|---|---|---|
| Code to write | None for the API | One statement per endpoint |
| Which endpoints exist | Tables, views and functions in the exposed schemas | Only the ones you add |
| Access rules | Grants and row-level security policies in SQL | Middlewares and hooks in Rust |
| Business logic | SQL functions, Edge Functions (TypeScript) | Rust functions in the same project, unit-testable |
| Databases | PostgreSQL | SQLite, PostgreSQL, MySQL, MariaDB |
| Included | Auth, storage, realtime; offered as a hosted service | None of these; you run it yourself |

**Pick Supabase or PostgREST** when your rules are naturally expressed as row-level security,
when you want auth, storage and realtime from one provider, or when you want no server code at
all.

**Pick Kervan** when the rules are application logic you want to read, test and review as code;
when you need a database other than PostgreSQL; or when you want an endpoint to exist only
because a line of code adds it.

## Kervan or Hasura

Hasura generates a GraphQL API from the database. Permissions are set per table, role and
operation, as row conditions and allowed columns. Saved GraphQL queries and mutations can also be
served as REST endpoints ("RESTified endpoints"). Custom logic goes into actions and event
triggers, which call HTTP webhooks you write.

**Pick Hasura** when your clients want GraphQL, or when many teams query the same data in
different shapes.

**Pick Kervan** when you want REST, and the logic next to the endpoint instead of in a separate
service.

## Kervan or plain axum and actix

With axum or actix and sqlx you write every handler yourself. Nothing is decided for you, and
nothing is hidden. An agent can write this code quickly.

The cost is reading. A list endpoint with filters, sorting, pagination, includes, validation,
errors and an OpenAPI description is a few hundred lines, and a reviewer must check each one:
that the admin check runs first, that every query uses the transaction, that the mail goes out
only after the commit. The comparison on the home page measures this on one
project: the same API in plain Rust is about six times as many lines.

**Pick plain axum** when most endpoints are not table operations: workflows, integrations,
streaming, unusual protocols. A framework for tables would mostly be in the way.

**Pick Kervan** when most endpoints are table operations. Kervan runs on axum, so the endpoints
that are not can still be [custom routes](../03-business-logic/07-custom-routes.md) in the same
app, and the whole app can be mounted inside a larger axum router with `app.router()`.

## Kervan or Loco

Loco is a Rust framework in the style of Rails. Its generators create migrations, models,
controllers and whole scaffolds, and it includes authentication (JWT), background workers,
mailers and migrations.

**Pick Loco** when you want the full-stack framework experience in Rust, with generators and
conventions doing much of the work.

**Pick Kervan** when you want the opposite trade: no generated controllers and no conventions to
learn, and every endpoint written out in one statement a reviewer can read. Kervan generates only
your schema.

## Kervan or Laravel, Rails, NestJS and Django REST

These frameworks are mature, widely used, and come with large ecosystems: auth, queues, admin
panels, migrations, hosting guides and many people who know them.

**Pick them** when your team works in their language, or when you need a framework that is
production-proven today. Kervan is an early MVP with one maintainer.

**Pick Kervan** when you want Rust, and when you prefer behaviour written in the code over
conventions. In Laravel and Rails, a model's table name is derived from its class name, and a
resource route maps to controller methods by name. Kervan derives nothing from names; a route
exists only if a statement adds it.

## When not to use Kervan

- **You need it in production now.** The API will change until 0.1, and
  it has had no security audit.
- **Most endpoints are not table operations.** Use plain axum, perhaps with Kervan for the parts
  that are.
- **You need GraphQL, WebSockets or server-sent events.** Kervan serves REST over HTTP only.
- **You need OAuth, social sign-in, two-factor codes or passkeys.** Password sign-in, sessions,
  tokens, JWT and API keys are [built in](../03-business-logic/05-authentication.md); these are not.
- **You need durable background jobs.** Events run after the commit in the same process; there is
  no persistent queue yet.
- **Nobody reviews the code.** Then the main reason for Kervan does not apply, and a zero-code
  tool may serve you better.

## What you give up, and how to get out

Kervan is a layer on top of axum, sqlx and plain Rust. When it does not do what you need (more in
[Escape hatches](../03-business-logic/08-escape-hatches.md)):

- Write a [custom route](../03-business-logic/07-custom-routes.md) with your own handler. It still
  gets Kervan's middlewares, transaction and error format.
- Add any tower layer for HTTP concerns, see [Extensions](../07-extensions/01-overview.md).
- Mount the app inside your own axum router with `app.router()`, next to routes Kervan does not
  know about.
- Your schema, migrations and data are ordinary: leaving Kervan means rewriting endpoints, not
  moving data.

## Sources

What this page says about other tools was checked against their documentation in December 2026:

- Supabase: [Data REST API](https://supabase.com/docs/guides/api),
  [exposure of new tables](https://supabase.com/changelog/45329),
  [securing the Data API](https://supabase.com/docs/guides/api/securing-your-api),
  [Edge Functions](https://supabase.com/docs/guides/functions).
- PostgREST: [documentation](https://docs.postgrest.org/).
- Hasura: [RESTified endpoints](https://hasura.io/docs/2.0/restified/overview/),
  [permissions](https://hasura.io/docs/2.0/auth/authorization/permissions/),
  [action handlers](https://hasura.io/docs/2.0/actions/action-handlers/).
- Loco: [documentation](https://loco.rs/docs/), [auth tutorial](https://loco.rs/docs/tutorials/saas-with-auth/),
  [README](https://github.com/loco-rs/loco).
- Laravel: [Eloquent table names](https://laravel.com/docs/eloquent).
- Rails: [Active Record basics](https://guides.rubyonrails.org/active_record_basics.html).

If something here is out of date, please open an issue.
