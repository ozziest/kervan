# Bulk and filtered writes

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

Many rows in one request, in one transaction, all or none: "import these 100 users", "publish
the selected posts", "delete the selected posts", "empty the trash". Each is an endpoint of its
own, opt-in, at the fixed path `/{path}/bulk` (`/{path}/bulk/force` for `bulk_force_delete`).

```rust golden=src/tables/users.rs#users_bulk_insert
// POST /users/bulk {"items": [{..}, ..]}: admins import up to 100 users at once, all or none.
// The same rules and hooks as sign-up, once per item: a second item with the email of the
// first fails `email_must_be_unique`, because the first is already written in this transaction.
users
    .bulk_insert()
    .with(admin_only)
    .max_items(100)
    .fillable(FIELDS)
    .fillable([EMAIL])
    .validation(validation().field(EMAIL, [required(), email(), max(255)]))
    .timestamps(CREATED_AT, UPDATED_AT)
    .before_insert(normalize_email)
    .before_insert(email_must_be_unique);
```

```rust golden=src/tables/posts.rs#posts_bulk
// PATCH /posts/bulk {"ids": [..], "set": {"published": true}}: publish the selected posts.
// DELETE /posts/bulk {"ids": [..]}: soft-delete them.
// DELETE /posts/bulk/force {"ids": [..]}: delete them for real, soft-deleted or not.
// Admins only, at most 100 ids, all or none: one id that is not found (or not visible) is a
// 404 and nothing changes.
posts
    .bulk_patch()
    .with(admin_only)
    .max_items(100)
    .fillable([PUBLISHED])
    .touch(UPDATED_AT)
    .sync_search(&POSTS_INDEX);
posts
    .bulk_delete()
    .with(admin_only)
    .max_items(100)
    .sync_search(&POSTS_INDEX);
posts
    .bulk_force_delete()
    .with(admin_only)
    .max_items(100)
    .sync_search(&POSTS_INDEX);
```

```
POST   /api/users/bulk  {"items": [{"email": "a@x.io", "name": "Ada"}, {..}]}   201 {"data": [row, row]}
PATCH  /api/posts/bulk  {"ids": [3, 7], "set": {"published": true}}              200 {"data": [row, row]}
DELETE /api/posts/bulk  {"ids": [3, 7]}                                          200 {"deleted": 2}
DELETE /api/posts/bulk/force  {"ids": [3, 7]}                                    200 {"deleted": 2}
```

- **All or none, always.** Every bulk endpoint runs in one transaction without `.transaction()`.
  Any failure (a bad item, a missing id, a hook's `Err`, a database error) rolls everything back.
  There is no partial success (`207`).
- **The limit is required** (`KERVAN-E107`): `.max_items(n)` (1 to 10 000) or
  `.unlimited("why")`. More items than `n` is `400 bulk.too_many` (`params.max`), before
  anything is read. An empty list is `400 bulk.empty`. The transaction stays open until the last
  item is written, so keep `n` as small as the screen that sends it needs.
- **Checks first, writes after.** `bulk_insert` checks every item (fillable, rules, column types,
  `.must_exist`) before the first INSERT; `bulk_patch` checks the rules on every row with `set`
  on top. Failing items come back together, and nothing is written:

  ```json
  { "code": "validation", "message": "The request has invalid items.", "params": {},
    "items": { "1": { "name": [{ "code": "required", "params": {}, "message": ".." }] },
               "2": { "age": [{ "code": "type.integer", .. }] } } }
  ```

  The key is the item's index in `items` (`bulk_insert`) or its id (`bulk_patch`). A column type
  error in `set` is listed under every row.
- **The same hooks as the single-row endpoints, once per item**, so a rule lives in one
  function: `bulk_insert` takes `before_insert` / `after_insert` (`BeforeInsert`, `AfterInsert`),
  `bulk_patch` takes `before_patch` / `after_patch` (`BeforeUpdate`, `AfterUpdate`; `ctx.item` is
  that row as stored), `bulk_delete` and `bulk_force_delete` take `before_delete` /
  `after_delete`. In each per-item
  hook `ctx.req.body()` is that item (`bulk_insert`) or `set` (`bulk_patch`). A hook that reads
  the database sees the items written before it (same transaction): `email_must_be_unique`
  refuses the second of two items with one email. `after_commit_event` runs once per row, after
  the commit.
- **Every id must be found.** `bulk_patch`, `bulk_delete` and `bulk_force_delete` find the rows like their single-row
  forms (`.under(..)` parent, `.where_eq(..)`, the table's `api.scope(..)`, soft delete). One id
  that is not found is `404 item.not_found` with `params.missing` (the ids, in request order),
  and nothing is written. A soft-deleted row is not found, except by `bulk_force_delete`. A repeated id counts once. An id that
  does not fit the primary key is `400 bulk.id_unacceptable` (`params.index`).
- **Writes are one statement per row**, in the order of `items` / `ids`: the hooks may change
  each row's form, and each statement returns its row (`RETURNING *`; on MySQL the row is read
  back by its key in the same transaction). The responses list the rows in request order.
- **Body**: a JSON object (`400 bulk.malformed` with `params.expected` otherwise, and for a form
  or multipart body; an item that is not an object adds `params.index`). The request size limit
  (`AppConfig::request_body_limit`, `413 body.too_large`) applies to the whole body.
- `bulk_delete` soft-deletes with `.soft_delete(..)` and deletes for real without it; it answers
  how many rows it deleted. `bulk_force_delete` (`DELETE /{path}/bulk/force`, returns the same
  `BulkDelete` config type) deletes for real, soft-deleted rows included, like `force_delete`
  for one row; it needs `.soft_delete(..)` (`KERVAN-E013`). Give it to as few users as possible.
  `bulk_insert` and `bulk_patch` answer `{ "data": [..] }`, each row through the view.
- No `ETag` on bulk responses and no `If-Match` ([concurrency.md](concurrency.md)); `KERVAN-E108` with `.require_if_match()`.
- Cache and search: `.invalidate_cache()` clears the table once; `.sync_search(&INDEX)` sends
  every written row (`KERVAN-E043`, `KERVAN-E046` as on any write).
- Not on a `.through(..)` resource (`KERVAN-E091`). Nested resources work: `bulk_insert` sets the
  parent link on every item.
- Rate limits count requests, so one bulk request is one hit however many items it carries. Give
  a bulk endpoint its own, smaller `RateLimit` in a middleware ("Middlewares" in [hooks.md](hooks.md)).
- OpenAPI: `requestBody` is the list (`minItems`, `maxItems` from `.max_items(n)`) of the item
  schema the single-row endpoint has; the `400` lists `BulkValidationErrors` (`items`), and
  `bulk_patch` / `bulk_delete` / `bulk_force_delete` document the `404` with `params.missing`.

## Filtered writes: `patch_where`, `delete_where`

The same bulk flow, but the client picks the rows with a filter (`?q=`, the syntax of reads,
"Query language" in [queries.md](queries.md)) instead of a list of ids: "unpublish every post of user 7", "delete every read
notification". The path is the resource itself: `PATCH /{path}` and `DELETE /{path}`.

```rust golden=src/tables/posts.rs#posts_where
// PATCH /posts?q={"user_id":7} {"published": false}: unpublish every post of user 7.
// DELETE /posts?q={"published":false}: soft-delete every unpublished post.
// The client must send a filter, and only on these columns. Admins only; more than 100
// matching posts is a 400 and nothing changes.
posts
    .patch_where()
    .with(admin_only)
    .filter(USER_ID, [Op::Eq])
    .filter(PUBLISHED, [Op::Eq])
    .require_filter()
    .max_items(100)
    .fillable([PUBLISHED])
    .touch(UPDATED_AT)
    .sync_search(&POSTS_INDEX);
posts
    .delete_where()
    .with(admin_only)
    .filter(USER_ID, [Op::Eq])
    .filter(PUBLISHED, [Op::Eq])
    .require_filter()
    .max_items(100)
    .sync_search(&POSTS_INDEX);
```

```
PATCH  /api/posts?q={"user_id":7}  {"published": false}     200 {"data": [row, row]}
DELETE /api/posts?q={"published":false}                     200 {"deleted": 2}
```

- `patch_where()` returns `BulkPatch`, `delete_where()` returns `BulkDelete`: the same config
  types, hooks (`before_patch`, `before_delete`, ..), rules, policy, cache and search settings as
  `bulk_patch` / `bulk_delete`. The `PATCH` body is what `set` is there: the fields to write.
- **Which rows**: `.filter(COLUMN, ops)` and `.filter_related(RELATION, COLUMN, ops)` open `?q=`
  as on a read (`FilteredEndpoint` trait, in the prelude). The rows are the ones the filter
  matches inside `.where_eq(..)`, the table's `api.scope(..)`, the `.under(..)` parent, and
  without soft-deleted rows. A filter on a related table works like on reads.
- **Never every row by accident** (`KERVAN-E116`): the endpoint needs `.require_filter()` with
  at least one `.filter(..)` (a request without `q` is `400 filter.required`), or a
  `.where_eq(..)` that every request keeps. `.filter(..)` / `.require_filter()` on `bulk_patch` /
  `bulk_delete`, which take ids, is `KERVAN-E115`.
- **The limit counts matching rows**: `.max_items(n)` or `.unlimited("why")` (`KERVAN-E107`).
  When the filter matches more than `n` rows: `400 bulk.too_many` (`params.max`), nothing
  written. No match is not an error: `{"data": []}` / `{"deleted": 0}`.
- Then all as in `bulk_patch` / `bulk_delete`: one transaction, the policy for every row before
  any write, the rules on every row before any write (`400 validation` with `items` keyed by id),
  hooks once per row, one statement per row. `delete_where` soft-deletes with `.soft_delete(..)`.
- JS client: start with a `where` method on the resource and end with `.update(body)` or
  `.delete()` ([client-js.md](client-js.md)).
- Testing: `client.delete_json("/api/posts/bulk", json!({ "ids": [1, 2] }))` sends a `DELETE`
  with a body.
