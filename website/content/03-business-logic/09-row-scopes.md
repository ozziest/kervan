+++
title = "Row scopes"
description = "Say once, per table, which rows a client may see. Kervan adds it to every query it makes for a client on that table."
+++

"A user sees only their own posts" or "visitors see published posts, admins see drafts too" is a
rule about a table, not about one endpoint. Written as a `before_query` hook, it has to be
repeated on every list, show, update, patch, delete, search and include of that table, and one
forgotten endpoint leaks rows. A row scope is written once, per table.

## Writing one

A scope is an `async fn` that gets the request and returns which rows the caller may see. The
rule is yours; Kervan only applies it. In the example app, admins see every post, a signed-in
user sees published posts **or** their own drafts, and a visitor sees published posts only:

```rust golden=src/tables/posts.rs#visible_posts
```

One line connects it to the table, in the table's file:

```rust golden=src/tables/posts.rs#posts_scope
```

The context has the request (`ctx.req`), the database (`ctx.db`), the app state (`ctx.state`) and
the table. Read who is asking from the request, where your
[middleware](04-middleware-and-auth.md) put it. On routes that visitors use too, put
`auth::optional("auth")` there: it stores the signed-in user and lets visitors through
([authentication](05-authentication.md)). Returning an error (`Err(..)`) stops the request with
that error, for example a `401` when no one signed in.

The scope becomes part of the query it narrows: `WHERE <the endpoint's conditions> AND
(<scope>)`, one SQL statement. It sends no query of its own.

## What a scope can say

A scope is a condition tree, as wide as a client's [`?q=` filter](../02-core-concepts/03-querying.md):
every operator, AND and OR at any depth. It can also read another table in the same statement,
which `?q=` cannot.

| Builder | SQL |
|---|---|
| `Scope::all()` | every row (no condition) |
| `Scope::none()` | no row |
| `Scope::where_eq(c, v)` / `where_ne(c, v)` | `c = v` / `c <> v`; with `null`: `IS NULL` / `IS NOT NULL` |
| `where_gt`, `where_gte`, `where_lt`, `where_lte` `(c, v)` | `>`, `>=`, `<`, `<=` |
| `where_between(c, a, b)` / `where_not_between(..)` | `c [NOT] BETWEEN a AND b` (both ends included) |
| `where_in(c, values)` / `where_not_in(..)` | `c [NOT] IN (..)`; an empty list is `none()` / `all()` |
| `where_null(c)` / `where_not_null(c)` | `c IS [NOT] NULL` |
| `where_like(c, pattern)` / `where_not_like(..)` | `LIKE` on a text column; only `*` is a wildcard, as in `?q=` |
| `where_ilike(c, pattern)` / `where_not_ilike(..)` | case-insensitive `LIKE`; PostgreSQL and MySQL |
| `where_in_select(c, select, filter)` | `c IN (SELECT select FROM <its table> WHERE filter)` |
| `where_not_in_select(c, select, filter)` | `c NOT IN (SELECT ..)` |
| `Scope::fixed(RELATION)` | the relation's fixed conditions (`target_type = 'posts'`), `all()` without any; the filter of a `where_in_select` on a shared table |
| `a.and(b)`, `Scope::every([a, b, ..])` | `a AND b`; an empty list is `all()` |
| `a.or(b)`, `Scope::any([a, b, ..])` | `a OR b`; an empty list is `none()` |
| `.and_eq(c, v)`, `.and_in(c, values)` | short for `.and(Scope::where_eq(..))`, `.and(Scope::where_in(..))` |

`all()` and `none()` fold away, so a scope can be built up step by step: `x.or(Scope::all())` is
`all()`, `x.and(Scope::none())` is `none()`, and `Scope::any([Scope::none(), x])` is `x`.

### OR

```rust
// published = true OR user_id = 7
Scope::where_eq(posts::PUBLISHED, true).or(Scope::where_eq(posts::USER_ID, 7))

// team_id = 3 AND (user_id = 7 OR (published = true AND created_at >= '2026-01-01T00:00:00Z'))
Scope::where_eq(posts::TEAM_ID, 3).and(Scope::any([
    Scope::where_eq(posts::USER_ID, 7),
    Scope::where_eq(posts::PUBLISHED, true).and(Scope::where_gte(posts::CREATED_AT, "2026-01-01T00:00:00Z")),
]))
```

### Rows another table names: `where_in_select`

"My own shifts, or every shift of a department I manage" depends on another table. Do not
read that table yourself and pass a list of ids: the list can grow to thousands, and it costs
one more query on every request. `where_in_select` puts the other table in the same statement:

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

- The arguments are: the column of this table, the column of the other table it must be one of,
  and which rows of the other table count (`filter`, a scope on that table).
- `filter` can be any scope, and can hold another `where_in_select`, so a chain of tables works
  ("posts of the teams of the projects I lead").
- Nothing is added that you did not write: the other table's own row scope and soft delete are
  **not** applied inside. If deleted departments must not count, say so:
  `Scope::where_eq(departments::MANAGER_ID, me).and(Scope::where_null(departments::DELETED_AT))`.
- When the other table is shared by several tables (`audiences(target_type, target_id, ..)`),
  add the relation's fixed condition with `Scope::fixed(RELATION)`, or rows of another type
  with the same id count too:

  ```rust
  // activities.id IN (SELECT audiences.target_id FROM audiences
  //   WHERE audiences.target_type = 'activities' AND audiences.department_id IN (3, 4))
  Scope::where_in_select(activities::ID, audiences::TARGET_ID, Scope::fixed(AUDIENCES).and_in(audiences::DEPARTMENT_ID, [3, 4]))
  ```

  It is `all()` for a relation without fixed conditions. See
  [shared tables](../02-core-concepts/13-shared-tables.md#row-scopes).
- `filter = Scope::none()` makes `where_in_select` `none()` and `where_not_in_select` `all()`.
- `where_not_in_select` adds `<select> IS NOT NULL` to the inner query. In SQL, one `NULL` in
  a `NOT IN` list lets no row through; Kervan leaves those out so that cannot happen.

### NULL

`where_ne`, `where_not_in` and `where_not_like` do not let a row whose column is `NULL` through.
That is SQL's rule, and the same as `?q=`'s `$not`. To keep those rows, say so:
`Scope::where_ne(c, v).or(Scope::where_null(c))`.

## Mistakes

A scope is built without `Result`, so it reads like the rule it states. Kervan checks it when it
applies it, and a mistake is a `500` whose log names it:

- a column of another table (inside `filter`: a column that is not on the selected column's table);
- a value that does not fit its column (`"seven"` for a number);
- `null` where SQL would match nothing: `where_gt(c, null)`, a `where_between` end, a `LIKE`
  pattern, or a `null` in a `where_not_in` list. Use `where_null` / `where_not_null`;
- `LIKE` on a column that is not text;
- `ILIKE` on SQLite, which has no case-insensitive `LIKE`;
- `>`, `<` or `BETWEEN` on a `NUMERIC` column on SQLite, which compares it as text;
- `where_in_select` between columns of different kinds (integers match integers, text matches
  text; other types must be the same).

A `500` never shows the reason to the client, so a mistake does not leak rows or the schema.

## Where it applies

Every query Kervan makes **for a client** on that table:

- `paginate`, `cursor_paginate`, `list_all` and `show`: the rows and the totals leave out what
  the scope does not allow.
- `update`, `patch`, `delete` and `force_delete`: a row outside the scope is a `404`, as if it did
  not exist.
- `bulk_patch`, `bulk_delete` and `bulk_force_delete`: an id outside the scope is a missing id, `404` with
  `params.missing`, and nothing is written.
- Links (`attach`, `detach`, `sync`): only rows inside the scope are linked or unlinked.
- [Nested writes](../02-core-concepts/12-nested-writes.md) that link (`{"author": {"id": 5}}`,
  `{"tags": [1, 2]}`): a key outside the related table's scope is a `reference` error, as if the
  row did not exist.
- `search`: the database and the search engine both get it, so pages and totals are right (see
  below).
- Includes: `?with=posts` on a user brings only the posts the caller may see.
- `?q=` filters on a related table (`{"posts.title": ..}` on users) only match related rows inside
  that table's scope.
- Nested routes: `/users/{user_id}/posts` is a `404` when that user is outside the users scope.

It is added after your `before_query` hooks, so a hook can narrow further but cannot take the
scope away. A client's `?q=` filter cannot widen it either: it is added with `AND`, its own OR
groups stay inside it.

## Search endpoints

The search engine gets the same tree, OR groups included, so `total` and the pages count only
rows the caller may see.

- Every column the scope names on the searched table must be one of the index's `keys`, of a type
  the engine can match with that operator (numbers, dates and times compare; booleans, text, enums
  and UUIDs match exactly). `LIKE` never reaches an engine. Otherwise the search is a `500` that
  names the column.
- An engine cannot run SQL. On search endpoints only, each `where_in_select` is read from the
  database first, one query each, and sent to the engine as the list it returned.
- `Scope::none()` asks the engine nothing and answers an empty page.

## Where it does not

- **Inserts.** A scope narrows queries; it does not decide what a new row holds. Set the owner of
  a new row in a `before_insert` hook, from the session. This holds for `bulk_insert` too: the
  same hook runs once per item.
- **Upserts.** An upsert finds the row it overwrites by its unique columns, not by a query, so a
  scope cannot guard it. On a scoped table, guard it in `before_upsert` and say so with
  `.unscoped("why")`; without it the app does not start (`KERVAN-E084`).
- **Your own queries.** Hooks, custom routes, jobs and commands that use `ctx.db` or the database
  are your application's code. Kervan adds nothing to them.

## Scopes and policies

A scope answers "may the client see this row?"; outside it, every endpoint says `404`. A
[policy](10-actor-and-policies.md) answers "may the client change this row?" among the rows
they see; refused, the write is `403 authorization.denied`. A write first finds the row through
the scope, then asks the policy.

## Checks

- One scope per table (`KERVAN-E083`).
- A cached endpoint that reads a scoped table, its own or through an include or a parent, needs a
  [cache scope](../04-running-in-production/01-caching.md) that tells callers apart
  (`KERVAN-E085`). Kervan cannot know which part of a cache scope names the caller, so it only
  refuses a cache scope with no parts; choose one that names the session.

`cargo run -- kervan routes --explain "GET /api/posts"` shows the scope as
`▸ scope golden::tables::posts::visible_posts`, at the step where it runs.
