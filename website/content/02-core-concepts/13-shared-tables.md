+++
title = "Shared tables"
description = "One table that serves several others (target_type, target_id): a relation with a fixed condition, read and written like any other."
+++

Some tables serve more than one table. Notes, audiences, attachments or participants often look
like this:

```text
notes(id, target_type, target_id, body)
      'posts'      → target_id is a post's id
      'tags'       → target_id is a tag's id
```

`target_id` points at a different table on each row, and `target_type` says which one. This is
often called a *polymorphic* relation. A plain relation can only say "this column equals that
column", so it would mix the post notes with the tag notes that have the same `target_id`.

A **fixed condition** fixes this. `.where_eq(column, value)` on the relation says which rows
belong to it.

```rust golden=src/tables/notes.rs#post_notes_relation
```

The table stays as it is, so no migration is needed. Each table that owns notes gets its own
relation, with its own value (`"posts"`, `"tags"`, ..).

## What the condition does

Every use of the relation adds `AND notes.target_type = 'posts'`. Every write through it sets
the column to `'posts'`. You write the value once, in the relation, and Kervan never guesses it.

| Use | What happens |
|---|---|
| `?with=notes` include | only rows with `target_type = 'posts'` come |
| `?q={"notes.body":..}` related filter | the `EXISTS` (or, for has_one, the `LEFT JOIN .. ON`) holds the condition |
| nested route made with `Parent::from_relation(..)` | reads filter on it, insert sets it |
| a pivot with `.pivot_where_eq(..)` | the pivot join holds it; attach and sync write it, detach removes only these rows |
| `.nested(..)` (insert, update, patch) | new related rows (and pivot rows) get the value; a linked row must match it |
| `Scope::fixed(RELATION)` | the condition as a row scope, for `where_in_select` |

## A nested route on a shared table

The golden project publishes a post's notes at `/api/posts/{post_id}/notes`. The parent comes
from the relation, so the condition comes along:

```rust golden=src/tables/notes.rs#post_notes_routes
```

| Request | Answer |
|---|---|
| `POST /api/posts/7/notes` `{"body": "Check the dates."}` | `201 {"id": 1, "target_type": "posts", "target_id": 7, "body": "Check the dates."}` |
| `GET /api/posts/7/notes` | only the notes with `target_type = 'posts'` and `target_id = 7` |
| `GET /api/posts/7/notes`, with a tag's note whose `target_id` is also 7 | that note is not in the list |

`kervan routes --explain` shows the condition:

```text
GET /api/posts/{post_id}/notes  notes · paginate
  ..
     6  query.base              WHERE target_id = {post_id} AND target_type = 'posts'
POST /api/posts/{post_id}/notes  notes · insert
  ..
     8  form.bind_parent        notes.target_id = {post_id}, notes.target_type = 'posts'
```

The client never sends `target_type`. It is not fillable, and making it fillable or giving it
rules on a nested route is a startup error (`KERVAN-E019`), the same as for the link column.
The OpenAPI document says "`target_type` is always `"posts"`".

`Parent::new(..).link(..)` written by hand has no fixed condition. Use
`Parent::from_relation(RELATION, segment)` to get it.

For a `has_one` relation the fixed columns are on the parent's table, so the parent check uses
them: `/covers/{cover_id}/activities` with `has_one("cover", activities::COVER_ID,
images::ID).where_eq(images::KIND, "cover")` answers `404` when image `cover_id` is not a cover.

## A shared pivot table

A shared table can also link two tables. `audiences(target_type, target_id, department_id)`
says which departments an activity (or a news item) is for. `.pivot_where_eq(..)` makes it a
many-to-many:

```rust
pub const DEPARTMENTS: Relation = Relation::through(
    "departments", activities::ID, audiences::TARGET_ID, audiences::DEPARTMENT_ID, departments::ID,
)
.pivot_where_eq(audiences::TARGET_TYPE, "activities");
```

- `?with=departments` and `?q={"departments.name":..}` see only the activities' rows.
- A `.through(DEPARTMENTS)` resource lists through them. `attach` and `sync` write
  `target_type = 'activities'` into each new pivot row. `detach` and `sync` delete only rows with
  `target_type = 'activities'`, so the news' rows with the same `target_id` stay.
- A `before_link` hook may not `ctx.set(..)` a fixed column (a 500 that names it).
- `.where_eq(..)` on a `through` relation is about the other table (`departments`), not the
  pivot. Both may be used together.

## Values and checks

| Method | Column types |
|---|---|
| `.where_eq(column, "text")` / `.pivot_where_eq(..)` | `Text`, `Varchar(n)` (at most `n` characters), `Enum` (one of its values) |
| `.where_eq_int(column, 3)` / `.pivot_where_eq_int(..)` | `Integer` (32-bit range), `BigInt` |
| `.where_eq_bool(column, true)` / `.pivot_where_eq_bool(..)` | `Boolean` |

A relation is a `const`, so these are checked while compiling. Each of these is a compile error:

- the column is not of the other table (or, for `pivot_where_eq`, of the pivot);
- the column is one of the relation's link columns;
- the value does not fit the column type;
- the same column twice, or more than 4 conditions;
- `pivot_where_eq` on a relation without a pivot.

`Relation::describe()`, and so `--explain` and every error that names the relation, ends with
` WHERE notes.target_type = 'posts'`.

## Not the same as `Include::where_eq`

[`Include::where_eq`](05-includes.md) narrows one include on one endpoint, for example
"only approved comments". `Relation::where_eq` is part of the relation: it holds wherever the
relation is used, reads and writes, and is the value Kervan writes. Use the relation for "which
rows are this table's at all", and the include for "which of them to show here".

## Row scopes

`Scope::fixed(RELATION)` turns the condition into a scope, for a
[`where_in_select`](../03-business-logic/09-row-scopes.md) that reads the shared table:

```rust
// activities.id IN (SELECT audiences.target_id FROM audiences
//   WHERE audiences.target_type = 'activities' AND audiences.department_id IN (3, 4))
Scope::where_in_select(activities::ID, audiences::TARGET_ID, Scope::fixed(AUDIENCES).and_in(audiences::DEPARTMENT_ID, [3, 4]))
```

Without `Scope::fixed`, a news item's audience with the same `target_id` would let the activity
through. It returns all of the relation's conditions; a `through` relation with both
`.where_eq` and `.pivot_where_eq` has them on two tables, and one `where_in_select` reads one
table.

## Nested writes

With [nested writes](12-nested-writes.md), new related rows get the fixed value and the client
cannot send it (`not_allowed` under `notes.0.target_type`). A key to link must name a row that
matches the condition; another one is `reference`, as if it did not exist. Listing a fixed
column in `.create([..])` is a startup error (`KERVAN-E124`).

## Or: one table per owner

Separate tables (`post_notes`, `tag_notes`) are a fine design too. Each one gets a real foreign
key, and a plain relation needs no condition. The number of tables is not a problem. Use a
shared table when it already exists, or when its rows are handled the same way for every owner.
Write it with `.where_eq` then; a relation without it would mix the owners' rows.

## Errors

| Code | When |
|---|---|
| compile error | wrong table, link column, type, duplicate, more than 4 (above) |
| `KERVAN-E019` | a fixed column of the parent relation is fillable or has rules on a nested route |
| `KERVAN-E124` | a fixed column in `.nested(..)`'s `.create([..])`, or in `.pivot_timestamps(..)` |
| `400 validation` `not_allowed` | the client sent a fixed column in a nested row |
| `400 validation` `reference` | a nested link or `attach` names a row of another type |
| `404 item.not_found` | a nested route's item, or a `has_one` parent, of another type |
