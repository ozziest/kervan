+++
title = "Security model"
description = "What a client can and cannot do with a Kervan API, what Kervan checks for you, and what stays your job."
+++

A Kervan API lets clients filter, sort and pick fields with query parameters. That can sound
like letting the client write SQL. It is not: every query feature is closed until an endpoint
opens it, and every value goes through the table's column types before any SQL runs. This page
lists what a client can do, what Kervan refuses, and what stays your job.

> [!WARNING] No audit yet
> Kervan has had no security audit. The rules below are what the code does and what its tests
> check, not a third-party review.

## What a client can do

Only what an endpoint statement opened, on that endpoint:

| Client sends | Allowed when the endpoint has | Not opened | Opened, but not for this |
|---|---|---|---|
| `?q={"title.$like":"rust*"}` | `.filter(TITLE, Ops::TEXT)` | `400 query.not_enabled` | `400 filter.not_allowed`, `filter.operator_not_allowed` |
| `?sort=-created_at` | `.sortable([CREATED_AT])` | `400 query.not_enabled` | `400 sort.not_allowed` |
| `?fields=id,title` | `.fields([ID, TITLE])` | `400 query.not_enabled` | `400 fields.not_allowed` |
| `?with=author` | `.include(AUTHOR, view)` | `400 query.not_enabled` | `400 include.unknown` |
| `?trashed=true` | `.with_trashed()` | `400 query.not_enabled` | |
| a body field | the field is in `.fillable(..)` | dropped, or `400` with `.reject_unknown()` | |

A parameter the endpoint did not open is a `400 query.not_enabled`, so a client learns at once
that it does not work instead of getting unfiltered rows.

## What Kervan checks on every request

- **Values are typed.** Every value from the URL or the body is converted to its column's type
  before SQL runs. `{"age":"18x"}` on an integer column is a 400, not a query.
- **SQL text comes from your code.** Column and table names come from the generated schema
  consts; client values are always bound parameters. Raw SQL must be a `&'static str`.
- **Filters are bounded.** At most 6 levels and 40 conditions per filter, and 1 to 100 values in
  an `$in`. AND and OR may not be mixed at one level, so a filter means one thing.
- **A client filter cannot widen the query.** It is one parenthesized group, ANDed with the parent
  link, the soft delete filter, `.where_eq` conditions, the row scope and hook conditions. `$or` cannot reach
  rows they exclude.
- **Lists are bounded.** `paginate` always has a maximum page size. A has_many include needs a
  limit, or an `.unlimited("why")` that `--explain` shows. `list_all` has no limit by design;
  use it only for small tables.
- **Mass assignment is closed.** Only fillable fields reach the row. A nested resource's parent
  link cannot be fillable (`KERVAN-E019`); Kervan sets it from the URL. So are a relation's fixed
  columns on a shared table (`target_type`): the relation decides them, never the client.
- **Row scopes are everywhere.** A table's [row scope](../03-business-logic/09-row-scopes.md) is
  written once and added to every query Kervan makes for a client on that table, after the hooks,
  so a forgotten endpoint, include or search cannot show rows outside it. It is a condition tree
  (OR groups, `where_in_select`) inside the same SQL statement, so a rule never has to be
  rebuilt as a list of ids. A scope mistake (a wrong column or value) is a `500` that shows the
  client nothing.
- **Soft delete is everywhere.** Written once on the resource, it applies to every endpoint and
  include, so a forgotten line cannot show deleted rows.
- **Parents are checked after middlewares.** On `/users/{user_id}/posts`, a caller who is not
  allowed in gets the middleware's error before Kervan looks the parent up, so a 404 cannot reveal
  which users exist.
- **Errors do not echo input.** No error message or param repeats what the client sent. A test
  sends a marker in every parameter and checks that no response contains it.
- **Bodies are bounded.** `request_body_limit` (2 MiB), `upload_max_files` (10) and
  `upload_max_file_size` (10 MiB) by default.
- **Panics are contained.** A panic in a hook or handler is a `500 internal`, its detail goes to
  the log, and the transaction rolls back.
- **No `unsafe`.** The library forbids `unsafe` code, and request code has no `unwrap` or
  `expect`.

## What Kervan checks at startup

Some mistakes would be security bugs at runtime, so they stop the app before it serves:

- A cached endpoint must say who may share an entry (`cache_scopes`, `KERVAN-E055`), so one
  caller's answer is not served to another. A Redis store needs a key secret (`KERVAN-E040`), so
  cache keys do not hold readable client values.
- A response that sets a cookie is never cached.
- Docs, the OpenAPI document and the route list are off until you turn them on.

All startup checks are listed on the [errors page](../05-api-and-clients/03-errors.md).

## What stays your job

- **Who may call what.** Kervan builds the sign-in for you
  ([Authentication](../03-business-logic/05-authentication.md)), but you decide which endpoints
  need it. Put `auth::required(..)` or a [middleware](../03-business-logic/04-middleware-and-auth.md)
  of your own on each one. An endpoint without one is public. Which rows a caller may see or
  change is your [row scope](../03-business-logic/09-row-scopes.md) or your hooks.
- **Rate limits** where abuse is likely, such as sign-up and login
  ([Rate limits](02-rate-limits.md)).
- **What you open.** Each `.filter(..)`, `.sortable(..)` and `.include(..)` is a decision. A
  filter on an unindexed column can be slow; an include can show more than the endpoint should.
  Views hide columns a client must not see ([Views](../02-core-concepts/06-views.md)).
- **Raw SQL and custom routes.** They run your code; the rules above apply only to what goes
  through Kervan.
- **Uploaded files.** Check their bytes and store them under your own names
  ([File uploads](../07-extensions/06-file-uploads.md)).
- **HTTP headers.** CORS and security headers are tower layers you add
  ([CORS](../07-extensions/02-cors.md), [Security headers](../07-extensions/03-security-headers.md)).
