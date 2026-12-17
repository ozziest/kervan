+++
title = "Soft delete"
description = "DELETE marks the row instead of removing it, and every read skips it."
+++

Soft delete is a setting of the whole resource, written once. Every endpoint follows it, so no
endpoint can forget it.

## The setting

```rust golden=src/tables/posts.rs#posts_soft_delete
```

The column is a nullable timestamp (`KERVAN-E017`). With it, `DELETE` sets the column instead of
removing the row, and every read skips the row:

| Endpoint | With `soft_delete` |
|---|---|
| paginate, list_all, show | deleted rows are not there |
| update, patch | a deleted row is a `404` |
| delete | sets the column; a second delete is a `404` |
| force_delete | removes the row for real, deleted or not |
| bulk_patch, bulk_delete | a deleted row is a missing id: `404` with `params.missing`, nothing written |
| bulk_delete | sets the column on every row |
| bulk_force_delete | removes every row for real, deleted or not; a missing id is a `404`, nothing deleted |
| includes of this table, from any resource | deleted rows never come |
| `.with_trashed()` | opens `?trashed=true` on a read endpoint: deleted rows are listed too |

The golden project lets only admins delete posts, and remove them for good:

```rust golden=src/tables/posts.rs#posts_delete
```

`force_delete`, `bulk_force_delete` and `with_trashed` without `soft_delete` are build errors
(`KERVAN-E013`): without soft delete, `delete` and `bulk_delete` already delete for real.

What Kervan does not do for you:

- The filter is on Kervan's own queries. A `SelectQuery` you build in a hook sees every row. Add
  `.where_null(posts::DELETED_AT)?` when you mean live rows.
- A deleted row still exists, so foreign keys still point at it.
- Keep the column out of `fillable`, or clients could hide and restore rows.
