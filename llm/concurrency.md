# Concurrent edits

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

Without it, two clients that edit the same row both succeed and the second silently overwrites
the first (a "lost update"). `.version(column)` turns on optimistic locking with the standard
HTTP headers (RFC 9110 `ETag`, `If-Match`, `If-None-Match`). It is opt-in, per resource.

```rust
api.etag_secret(&kervan::env::required("KERVAN_ETAG_SECRET")?); // at least 32 bytes, the same on every server

let docs = api.resource("docs", &docs::TABLE);
docs.version(docs::UPDATED_AT);       // or an integer column: docs::VERSION
docs.require_if_match();              // optional: a write without If-Match is a 428
docs.insert().fillable([docs::TITLE]).timestamps(docs::CREATED_AT, docs::UPDATED_AT);
docs.show();
docs.update().fillable([docs::TITLE]).touch(docs::UPDATED_AT);
docs.patch().fillable([docs::TITLE]).touch(docs::UPDATED_AT);
docs.delete();
```

```
GET   /api/docs/7                          200  ETag: "3f9c..."
GET   /api/docs/7   If-None-Match: "3f9c.."  304  (no body)
PATCH /api/docs/7   If-Match: "3f9c.."       200  ETag: "a01b..."   (the new version)
PUT   /api/docs/7   If-Match: "3f9c.."       412  precondition.failed (someone wrote in between)
```

| Request | What happens |
|---|---|
| `show`, `insert`, `upsert`, `update`, `patch` | the response has `ETag` (of the raw row, before the view) |
| `GET` + `If-None-Match` that matches | `304`, same headers, no body; also for a response from the cache; weak `W/".."` matches |
| `update` / `patch` / `delete` / `force_delete` + `If-Match` that matches | the write runs as `UPDATE .. WHERE pk = {id} AND version = <found value>`; if another write got in between, 0 rows → `412` |
| the same, with an `If-Match` that does not match | `412 precondition.failed`, nothing runs (a weak tag never matches `If-Match`) |
| `If-Match: *` | passes when the row exists (404 otherwise) |
| no `If-Match` | not conditional (last write wins), or `428 precondition.required` with `.require_if_match()` |

- The ETag is `"<32 hex>"`, a keyed BLAKE3 hash of table, id and version value. The raw
  `updated_at` or counter never leaves the server. A new `etag_secret` changes every ETag:
  clients holding an old one get a `412` and read the row again.
- The check is in the `WHERE` of the write itself, never "read, compare, then write", so two
  requests racing cannot both pass.
- The version column must be `NOT NULL` and a `Timestamp`, `Integer` or `BigInt`, not the
  primary key (`KERVAN-E103`). Who changes it (`KERVAN-E104`):
  - a timestamp: every `update` and `patch` says `.touch(column)`, every `upsert`
    `.timestamps(_, column)` (microsecond precision; on SQLite let Kervan write it, not a
    `DEFAULT CURRENT_TIMESTAMP`, so the stored text has Kervan's format);
  - an integer (`version BIGINT NOT NULL DEFAULT 1`): Kervan writes `version = version + 1` on
    every update and patch that changes something. It must not be fillable, and the resource
    has no `upsert`.
- `.require_if_match()` without `.version(..)` is `KERVAN-E105`; `.version(..)` without
  `api.etag_secret(..)`, or a secret under 32 bytes, is `KERVAN-E106`.
- Bulk writes ([bulk.md](bulk.md)) send no `ETag` and read no `If-Match`: one request writes many rows. An
  integer version still counts up on every row `bulk_patch` changes, and a timestamp version
  needs `.touch(column)` on `bulk_patch` (`KERVAN-E104`), so the ETag of every changed row
  changes. A resource with `.require_if_match()` cannot have `bulk_patch`, `bulk_delete` or `bulk_force_delete`
  (`KERVAN-E108`): they would write past the promise.
- Lists (`paginate`, `list_all`, `cursor_paginate`, `search`) send no ETag. A client that wants
  to edit a listed row reads it with `show` first (or shows `updated_at` in the view itself).
- Only resources with `.version(..)` get ETags; other resources send none.
- `ctx.db.update(..)` / `ctx.db.delete(..)` in your own code are not conditional and do not add
  1 to an integer version: write the version yourself there if the row must change its ETag.
- MCP tool calls send no `If-Match`: with `.require_if_match()` an MCP update or delete
  answers `428`; leave writes of such a resource out of the MCP profile (`.no_mcp()`).
- Browsers: a page on another origin can read `ETag` and send `If-Match` only if your CORS layer
  lists them (`expose_headers: [ETAG]`, `allow_headers: [IF_MATCH, IF_NONE_MATCH]`).
- `kervan-client`: `etagOf(row)` gives the ETag of a row a call returned, and
  `posts.patch(id, body, { ifMatch: etagOf(post) })` sends it ([client-js.md](client-js.md)).
- OpenAPI: the item operations document the `If-Match` / `If-None-Match` header parameters
  (`required` with `.require_if_match()`), the `ETag` response header and the `304`, `412` and
  `428` answers.
