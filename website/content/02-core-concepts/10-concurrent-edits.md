+++
title = "Concurrent edits"
description = "ETag and If-Match: a write that would overwrite someone else's change is refused with a 412."
+++

Two people open the same post, both edit it, both save. Without a check the second save
silently overwrites the first: a *lost update*. `.version(..)` stops that with the standard HTTP
headers (`ETag`, `If-Match`, `If-None-Match`, RFC 9110). It is opt-in, per resource.

## The setting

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

## What the client sees

```
GET   /api/docs/7                            200  ETag: "3f9c..."
GET   /api/docs/7   If-None-Match: "3f9c.."  304  (no body)
PATCH /api/docs/7   If-Match: "3f9c.."       200  ETag: "a01b..."   (the new version)
PUT   /api/docs/7   If-Match: "3f9c.."       412  precondition.failed (someone wrote in between)
```

| Request | What happens |
|---|---|
| `show`, `insert`, `upsert`, `update`, `patch` | the response carries an `ETag` |
| `GET` with an `If-None-Match` that matches | `304`, no body; also when the answer came from the cache |
| `update`, `patch`, `delete`, `force_delete` with a matching `If-Match` | the write runs only if the row still has that version |
| the same with an old `If-Match` | `412 precondition.failed`, nothing is written |
| `If-Match: *` | passes when the row exists |
| no `If-Match` | the write is not conditional, or `428 precondition.required` with `.require_if_match()` |

The check is part of the write itself: `UPDATE .. WHERE id = 7 AND updated_at = <the version
you read>`. Kervan never reads, compares and then writes, so two requests that race cannot both
pass.

## The version column

The column is `NOT NULL`, and a timestamp or an integer (`KERVAN-E103`). Every write must change
it, and the build checks that (`KERVAN-E104`):

- **A timestamp** (`updated_at`): every `update` and `patch` has `.touch(updated_at)`, every
  `upsert` has it as the second column of `.timestamps(..)`.
- **An integer** (`version BIGINT NOT NULL DEFAULT 1`): Kervan writes `version = version + 1` on
  every update and patch. Clients cannot set it (it may not be fillable), and the resource has no
  upsert.

The ETag is a keyed hash of the table, the id and the version, so the raw timestamp or counter
never leaves the server. A new `etag_secret` changes every ETag: clients holding an old one get a
`412` and read the row again.

## Good to know

- Lists send no ETags. To edit a listed row, read it with `show` first.
- [Bulk writes](11-bulk-operations.md) send no ETag and read no `If-Match`. `bulk_patch` still
  counts an integer version up on every row, and needs `.touch(..)` for a timestamp version
  (`KERVAN-E104`), so every changed row gets a new ETag. A resource with `.require_if_match()`
  cannot have `bulk_patch`, `bulk_delete` or `bulk_force_delete` (`KERVAN-E108`).
- Your own `ctx.db.update(..)` calls are not conditional and do not count an integer version up.
- MCP tool calls send no `If-Match`. With `.require_if_match()`, leave the resource's writes out
  of MCP (`.no_mcp()`).
- A browser page on another origin needs CORS to expose `ETag` and allow `If-Match` and
  `If-None-Match` ([CORS](../07-extensions/02-cors.md)).
- The OpenAPI document lists the headers and the `304`, `412` and `428` answers.

## From the JavaScript client

```ts
import { etagOf } from "kervan-client";

const post = await api.resource("posts").show(7);
await api.resource("posts").patch(7, { title: "New" }, { ifMatch: etagOf(post) });
// 412 precondition.failed: someone changed it since. Show it again and let the user decide.
```
