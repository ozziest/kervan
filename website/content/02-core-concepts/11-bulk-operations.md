+++
title = "Bulk operations"
description = "Insert, patch or delete many rows in one request and one transaction: all of them, or none."
+++

An admin imports 100 users, publishes the selected posts, deletes the selected comments. Doing
that with one request per row is slow, hits the rate limits, and can stop halfway: 60 rows
written, 40 not. The bulk endpoints do it in one request and one transaction. Either every row is
written, or none is.

| Statement | Route and body | Success |
|---|---|---|
| `users.bulk_insert()` | `POST /api/users/bulk` `{"items": [{..}, {..}]}` | `201` and `{ "data": [rows] }`, in the order of `items` |
| `posts.bulk_patch()` | `PATCH /api/posts/bulk` `{"ids": [3, 7], "set": {..}}` | `200` and `{ "data": [rows] }`, in the order of `ids` |
| `posts.bulk_delete()` | `DELETE /api/posts/bulk` `{"ids": [3, 7]}` | `200` and `{ "deleted": 2 }` |
| `posts.bulk_force_delete()` | `DELETE /api/posts/bulk/force` `{"ids": [3, 7]}` | `200` and `{ "deleted": 2 }` |
| `posts.patch_where()` | `PATCH /api/posts?q={"user_id":7}` `{..}` | `200` and `{ "data": [rows] }` |
| `posts.delete_where()` | `DELETE /api/posts?q={"published":false}` | `200` and `{ "deleted": 2 }` |

They are opt-in: a resource has them only when you write the line. `bulk` is a fixed path
segment and wins over `{id}`, so `/posts/bulk` never reaches `show`, and a text key `"bulk"`
cannot be read with it.

## Importing rows: `bulk_insert`

The golden project lets admins import users with the same rules and hooks as sign-up:

```rust golden=src/tables/users.rs#users_bulk_insert
```

`bulk_insert` takes everything `insert` takes (`fillable`, `validation`, `must_exist`,
`timestamps`, `view`, the `before_insert` and `after_insert` hooks), plus the item limit.

The hooks are the same functions `insert` uses, and they run once per item. So a rule written
for sign-up also holds for an import, with nothing to copy. In each call `ctx.form` is that item's
form and `ctx.req.body()` is that item.

## Changing many rows: `bulk_patch`

```rust golden=src/tables/posts.rs#posts_bulk
```

`set` holds the fields to write, the same on every row. Only fillable fields are taken. The rows
are found the way `patch` finds one: the parent of a nested resource, `.where_eq(..)`, the table's
[row scope](../03-business-logic/09-row-scopes.md) and soft delete all apply. The rules run on each
stored row with `set` on top, as with `patch`, so a `required` field need not be sent.

The `before_patch` hook runs once per row and sees that row as it is stored (`ctx.item`), so it can
decide per row. Every row is written with its own `UPDATE`, because a hook may change one row's
form and not another's.

## Deleting many rows: `bulk_delete`

`bulk_delete` finds the rows like `bulk_patch` and deletes them. With
[soft delete](07-soft-delete.md) it soft-deletes them. It answers how many rows it deleted.
`before_delete` and `after_delete` run once per row.

On a resource without soft delete, `bulk_delete` removes the rows for good. Opt into it only
where that is what you mean, and keep `.max_items(n)` small.

## Deleting many rows for good: `bulk_force_delete`

On a resource with soft delete, `bulk_force_delete` removes the rows for real: what
`force_delete` does for one row. It finds soft-deleted rows too, so "empty the trash" works
on rows that were soft-deleted before. The golden project offers it to admins next to
`bulk_delete` (in the block above):

```
DELETE /api/posts/bulk/force  {"ids": [3, 7]}   →  200 {"deleted": 2}
```

- It needs soft delete. Without it the app does not start (`KERVAN-E013`), because `bulk_delete`
  already deletes for real there.
- The rules of `bulk_delete` hold: one transaction, the item limit, the `before_delete` and
  `after_delete` hooks once per row, the parent, `.where_eq(..)` and the row scope. An id that is
  not found (never existed, already removed for real, outside the scope) is a `404` with
  `params.missing`, and nothing is deleted.
- Deleted for real is final: no `with_trashed` brings it back. Give it to as few users as
  possible (the golden project: admins only).

Its `--explain` shows the difference from `bulk_delete`: `query.base` is `WHERE pk IN {ids}`
with no `deleted_at IS NULL`, and `action.delete` is a real `DELETE .. WHERE pk (one per row)`.

## By a filter: `patch_where` and `delete_where`

Sometimes the client does not know the ids: "unpublish every post of user 7", "delete every read
notification". Listing the rows first and then sending their ids takes two requests, and the rows
can change in between. `patch_where` and `delete_where` take the rows a filter matches instead.
The filter is the [`q` of reads](03-querying.md), and the path is the
resource itself:

```rust golden=src/tables/posts.rs#posts_where
```

```
PATCH  /api/posts?q={"user_id":7}  {"published": false}   →  200 {"data": [rows]}
DELETE /api/posts?q={"published":false}                   →  200 {"deleted": 2}
```

`patch_where` is a `bulk_patch` and `delete_where` a `bulk_delete` that pick their rows another
way. They take the same settings and hooks, and everything else on this page holds for them: one
transaction, the policy, the rules on every row before any write, the hooks once per row. The
`PATCH` body is what `set` is for `bulk_patch`.

- **Which rows.** `.filter(COLUMN, ops)` and `.filter_related(RELATION, COLUMN, ops)` open `q`
  the way they do on a read. Nothing else can be filtered. The rows are the ones the filter
  matches inside `.where_eq(..)`, the table's [row scope](../03-business-logic/09-row-scopes.md)
  and the parent of a nested resource. Soft-deleted rows are left out.
- **Never every row by accident.** A request without `q` must not reach the whole table. The
  endpoint needs `.require_filter()` with at least one `.filter(..)`, or a `.where_eq(..)` that
  every request keeps. Without one of them the app does not start (`KERVAN-E116`). With
  `.require_filter()`, a request without `q` is `400 filter.required`.
- **The limit counts matching rows.** `.max_items(n)` is required here too. When the filter
  matches more than `n` rows the answer is `400 bulk.too_many` and nothing changes. No match is
  not an error: `{"data": []}` or `{"deleted": 0}`.
- `.filter(..)` and `.require_filter()` on `bulk_patch` or `bulk_delete`, which take ids, stop
  the app at startup (`KERVAN-E115`).

## All or none

Each bulk endpoint always runs in one transaction; you do not write `.transaction()`. The order
is fixed:

1. The body is read and the item count checked.
2. `bulk_patch`, `bulk_delete` and `bulk_force_delete`: every id is looked up. One missing id stops the request.
3. Every item is checked: fillable, rules, column types, `must_exist`. Every failing item is
   reported, and nothing has been written yet.
4. The items are written one by one, in order, each with its hooks.
5. Commit, then cache invalidation, search sync and the `after_commit` events (once per row).

When any step fails, including a hook that returns `Err` on the 40th item, the transaction rolls
back and nothing stays written. There is no partial success.

A failing item comes back under `items`, keyed by its index in `items` (`bulk_insert`) or by its
id (`bulk_patch`):

```json
400
{
  "code": "validation",
  "message": "The request has invalid items.",
  "params": {},
  "items": {
    "1": { "name": [{ "code": "required", "params": { "field": "name" }, "message": "The name field is required." }] },
    "4": { "email": [{ "code": "email", "params": { "field": "email" }, "message": "The email format is invalid." }] }
  }
}
```

An id that is not there (deleted, soft-deleted (except for `bulk_force_delete`), outside the
scope, or never existed) is a `404`
that names every missing id:

```json
404
{ "code": "item.not_found", "message": "Not every item is found on posts; nothing was written.", "params": { "table": "posts", "missing": [999] } }
```

A hook that reads the database sees the rows written before it in the same request. In the
golden project, two items with the same email: the second one's `email_must_be_unique` finds the
first, the request fails with `user.email_taken`, and neither user is kept.

## Policies

On a table with a [policy](../03-business-logic/10-actor-and-policies.md), every row is asked
before any validation or write: each item on `bulk_insert`, each stored row on `bulk_patch` and
`bulk_delete`. One refusal writes nothing. The `403 authorization.denied` names the row:
`params.item` (its index) on `bulk_insert`, `params.id` on the others.

## The item limit

Every bulk endpoint says how many items one request may carry. Without it the app does not start
(`KERVAN-E107`):

```rust
posts.bulk_delete().max_items(100);                                  // 1 to 10 000
importer.bulk_insert().unlimited("the importer sends one CSV page, at most 500 rows");
```

More items than the limit is `400 bulk.too_many` with `params.max`, before anything is read or
written. The whole transaction stays open until the last item is written, so pick the number the
screen that sends the request needs, not a large one "to be safe". The request size limit
(`request_body_limit`, `413 body.too_large`) applies to the whole body as well.

## Errors

| Status | Code | When |
|---|---|---|
| 400 | `bulk.malformed` | the body is not a JSON object with `items` (or `ids`, and `set` for `bulk_patch`); also a form or multipart body, which cannot hold a list. `params.expected` shows the shape; an item that is not an object adds `params.index` |
| 400 | `bulk.empty` | the list is empty |
| 400 | `bulk.too_many` | more items than `.max_items(n)`, or on `patch_where` / `delete_where` more matching rows (`params.max`) |
| 400 | `filter.required` | `patch_where` / `delete_where` with `.require_filter()`, and the request has no `q` |
| 400 | `bulk.id_unacceptable` | an id does not fit the primary key (`params.index`) |
| 400 | `validation` | a field of the body (`errors`), or of one or more items (`items`) |
| 404 | `item.not_found` | an id was not found (`params.missing`) |

A repeated id counts once. `ids` and `items` keep their order in the response.

## With other features

- **Concurrent edits.** Bulk responses carry no `ETag`, and bulk writes read no `If-Match`. An
  integer version still counts up on every row `bulk_patch` changes, and a timestamp version
  needs `.touch(..)` (`KERVAN-E104`). A resource with `.require_if_match()` cannot have
  `bulk_patch`, `bulk_delete` or `bulk_force_delete` (`KERVAN-E108`). See [concurrent edits](10-concurrent-edits.md).
- **Cache and search.** `.invalidate_cache()` clears the table's cache once, after the commit.
  `.sync_search(&INDEX)` sends every written row to the index.
- **Nested resources.** They work; `bulk_insert` sets the parent link on every item. A
  [`.through(..)` resource](01-resources-and-endpoints.md#links-over-a-pivot-table) has no bulk
  endpoints (`KERVAN-E091`).
- **Rate limits** count requests, so one bulk request is one hit. Give a bulk endpoint its own,
  smaller limit ([rate limits](../04-running-in-production/02-rate-limits.md)).
- **OpenAPI.** The body is a list of the item schema the single-row endpoint has, with `maxItems`
  from `.max_items(n)`. The `400` and `404` answers are documented.
- **The JavaScript client** has `bulkInsert`, `bulkPatch`, `bulkDelete` and `bulkForceDelete`
  ([JS client](../05-api-and-clients/05-js-client.md#bulk-writes)), and for the filtered ones
  `.where(..).update(..)` and `.where(..).delete()`
  ([JS client](../05-api-and-clients/05-js-client.md#filtered-writes)).

## `--explain`

`kervan routes --explain` lists the steps for one item; each item repeats the per-item steps. The
golden project's `bulk_patch`:

```
PATCH /api/posts/bulk  posts · bulk_patch → kervan::handlers::bulk_patch
  table        posts (pk: id, bigint)
  transaction  yes
  steps
     1  ▸ middleware golden::middlewares::notice_admin
     2  ▸ middleware golden::middlewares::require_admin
     3  transaction.open
     4  bulk.ids                ids: 1 to 100 · all or none
     5  query.base              WHERE pk IN {ids} AND deleted_at IS NULL
     6  ▸ scope golden::tables::posts::visible_posts  narrows every query on posts
     7  query.find              every id must be found → 404 with params.missing
     8  form.fillable           set: published
     9  form.validate           column types · rules see row + set · every row before any write
    10  form.touch              updated_at
    11  action.update           UPDATE .. WHERE pk RETURNING * (one per row)
    12  transaction.commit
    13  search.sync             queue the rows for posts (sent in the background)
```
