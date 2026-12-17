# Resources and endpoints

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

**Layout rule: a resource is a variable, and every endpoint is its own statement.**
`api.resource(path, &TABLE)` publishes a table and returns the resource. Each endpoint method
(`users.insert()`, `users.paginate(..)`, ...) adds one route and returns that endpoint, so its
settings chain on it. The statement ends with `;`. There is no `.add(..)`, no nesting, and no
function that returns an endpoint.

```rust
// src/tables/users.rs
use kervan::prelude::*;
use kervan::rules::{between, email, integer, max, min, required};

use crate::app::{AfterInsert, Api, BeforeDelete, BeforeInsert};
use crate::middlewares;
use crate::schema::users::{AGE, BIRTHDAY, CREATED_AT, EMAIL, NAME, TABLE, UPDATED_AT};
use crate::shared::{PAGINATE_DEFAULTS, admin_only, public_user};

const FIELDS: [Column; 3] = [NAME, AGE, BIRTHDAY];            // what update and patch may set

fn validation() -> Rules {                                    // a fn: rules hold closures and regexes
    Rules::new()
        .field(NAME, [required(), min(2), max(50)])
        .field(AGE, [integer(), between(13, 130)])
}

pub fn users(api: &mut Api) {
    let users = api.resource("users", &TABLE);                // path segment, table

    users                                                     // POST /users
        .insert()
        .transaction()
        .middleware(middlewares::signup_limit())
        .fillable(FIELDS)
        .fillable([EMAIL])                                    // appends: the email is set once, here
        .validation(validation().field(EMAIL, [required(), email(), max(255)]))
        .timestamps(CREATED_AT, UPDATED_AT)
        .before_insert(normalize_email)
        .before_insert(email_must_be_unique)
        .after_commit_event(send_welcome_email);

    users                                                     // GET /users
        .paginate(PAGINATE_DEFAULTS)
        .view(public_user());

    users.show();                                             // GET /users/{id}

    users                                                     // PUT /users/{id}
        .update()
        .fillable(FIELDS)
        .validation(validation())
        .touch(UPDATED_AT);

    users                                                     // DELETE /users/{id}
        .delete()
        .with(admin_only)                                     // a preset (below): 401 before anything else
        .before_delete(refuse_if_user_has_posts);
}

// ... the hooks: normalize_email, email_must_be_unique, send_welcome_email, refuse_if_user_has_posts

// src/tables/mod.rs
mod users;
pub use users::users;

// src/lib.rs
tables::users(&mut api);                                      // /api/users
```

- Field lists, relations and `PerPage` values are `const`. Rules and views are functions (`fn
  validation() -> Rules`): they hold closures, regexes and messages, which a `const` cannot.
- Calling an endpoint method twice adds the same route twice: `KERVAN-E030` at startup.
- The project's `rustfmt.toml` has `chain_width = 60`, so a chain longer than that puts one call
  per line, and a review diff shows one changed setting per line.

| Constructor | Route | Success |
|---|---|---|
| `users.insert()` | `POST {prefix}/{path}` | `201` + row |
| `users.upsert()` | `PUT {prefix}/{path}` | `201` + created row, or `200` + updated row ("Upsert" in this file) |
| `users.paginate(PerPage)` | `GET {prefix}/{path}` | `200` + `{ data, pagination }` |
| `users.cursor_paginate(PerPage)` | `GET {prefix}/{path}` | `200` + `{ data, pagination }` with cursors ("Cursor pages" in [queries.md](queries.md)); a resource has this or `paginate`, not both |
| `users.list_all()` | `GET .../{path}/all` | `200` + `[rows]` (no pages, no limit: small tables only) |
| `users.show()` | `GET .../{path}/{id}` | `200` + row |
| `users.update()` | `PUT .../{path}/{id}` | `200` + row |
| `users.patch()` | `PATCH .../{path}/{id}` | `200` + row |
| `users.delete()` | `DELETE .../{path}/{id}` | `204`, empty body (a soft delete with `soft_delete`) |
| `users.force_delete()` | `DELETE .../{path}/{id}/force` | `204`; deletes the row for real (needs `soft_delete`) |
| `users.bulk_insert()` | `POST .../{path}/bulk` `{"items": [{..}, ..]}` | `201` + `{ "data": [rows] }`, all or none ([bulk.md](bulk.md)) |
| `users.bulk_patch()` | `PATCH .../{path}/bulk` `{"ids": [..], "set": {..}}` | `200` + `{ "data": [rows] }`, all or none ([bulk.md](bulk.md)) |
| `users.bulk_delete()` | `DELETE .../{path}/bulk` `{"ids": [..]}` | `200` + `{ "deleted": n }`, all or none; soft with `soft_delete` ([bulk.md](bulk.md)) |
| `users.bulk_force_delete()` | `DELETE .../{path}/bulk/force` `{"ids": [..]}` | `200` + `{ "deleted": n }`, real deletes, soft-deleted rows included, all or none (needs `soft_delete`, [bulk.md](bulk.md)) |
| `users.route(route::get("/stats"))` | `GET .../{path}/stats` | what the handler returns ("Custom routes" in this file) |

`{id}` takes the primary key column name by default. `users.id_param("user_id")` renames it.
An id that does not match the key type returns `400 param.unacceptable` (`{"param": "id"}`; the value is not echoed).
`/all` and `/bulk` are fixed segments and always win over `/{id}`, so a text key `"all"` or
`"bulk"` cannot be shown (`GET /users/bulk` is a `405`).

## Builder methods (a method missing from a row does not exist on that type and will not compile)

Upsert has the same methods as insert, plus `.conflict_on([..])` and `.unscoped("why")` (on a
table with a row scope, "Row scopes" in [access.md](access.md)), and its hooks are `.before_upsert(f)` / `.after_upsert(f)`
("Upsert" in this file).

| Method | insert | paginate | list_all | show | update | patch | delete | force_delete |
|---|---|---|---|---|---|---|---|---|
| `.transaction()` (trait `Endpoint`) | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ |
| `.middleware(f)` (trait `Endpoint`, appends) | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ |
| `.after_commit_event(f)` (trait `Endpoint`) | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ |
| `.with(preset)` (trait `Endpoint`) | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ |
| `.mcp(tool)` / `.no_mcp()` (trait `Endpoint`, replace; [mcp.md](mcp.md)) | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ |
| `.where_eq(column, value)` (trait `ScopedEndpoint`, appends) | | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ |
| `.fillable([..])` (trait `WriteEndpoint`, appends) | ✔ | | | | ✔ | ✔ | | |
| `.validation(Rules)` (trait `WriteEndpoint`, replaces) | ✔ | | | | ✔ | ✔ | | |
| `.must_exist(Relation)` (trait `WriteEndpoint`, appends) | ✔ | | | | ✔ | ✔ | | |
| `.reject_unknown()` (trait `WriteEndpoint`; unknown body keys → 400) | ✔ | | | | ✔ | ✔ | | |
| `.form(Form)` (trait `WriteEndpoint`, replaces fillable + rules; for presets) | ✔ | | | | ✔ | ✔ | | |
| `.timestamps(created, updated)` | ✔ | | | | | | | |
| `.nested(Nested::..)` (appends; related rows in the same request, [nested-writes.md](nested-writes.md)) | ✔ | | | | ✔ | ✔ | | |
| `.key(Key::uuid_v7())` (generated primary key) | ✔ | | | | | | | |
| `.touch(updated)` | | | | | ✔ | ✔ | | |
| `.view(View)` (replaces) | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | | |
| `.per_page(n)` / `.max_per_page(n)` (replace one value of the `PerPage`) | | ✔ | | | | | | |
| `.without_total()` (no `COUNT(*)`; "Pagination" in [queries.md](queries.md)) | | ✔ | | | | | | |
| `.fields([..])` (appends) / `.fields_any()` (trait `ReadEndpoint`) | | ✔ | ✔ | ✔ | | | | |
| `.sortable([..])` (appends) / `.default_sort([desc(c)])` (replaces) | | ✔ | ✔ | | | | | |
| `.filter(column, ops)` / `.filter_related(relation, column, ops)` (trait `ReadEndpoint`, append) | | ✔ | ✔ | ✔ | | | | |
| `.with_trashed()` (trait `ReadEndpoint`; needs `soft_delete`) | | ✔ | ✔ | ✔ | | | | |
| `.include(relation, view)` / `.include_spec(Include)` (trait `ReadEndpoint`, append) | | ✔ | ✔ | ✔ | | | | |
| `.before_insert(f)`, `.after_insert(f)` and their `_event` forms | ✔ | | | | | | | |
| `.before_query(f)`, `.after_query(f)` and their `_event` forms | | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ | ✔ |
| `.before_update(f)`, `.after_update(f)` and their `_event` forms | | | | | ✔ | | | |
| `.before_patch(f)`, `.after_patch(f)` and their `_event` forms | | | | | | ✔ | | |
| `.before_delete(f)`, `.after_delete(f)` and their `_event` forms | | | | | | | ✔ | ✔ |

`cursor_paginate` has the read methods of paginate (`fields`, `filter`, `filter_related`,
`with_trashed`, `include`, `view`, `per_page`, `max_per_page`, `sortable`, `where_eq`, the
`before_query` / `after_query` slots and the `Endpoint` methods), with `.order([..])` (required,
replaces) instead of `.default_sort(..)`, and no `.without_total()` (it never counts).

`bulk_insert` has insert's methods, `bulk_patch` patch's methods without `.before_query` /
`.after_query`, and `bulk_delete` / `bulk_force_delete` delete's methods without them; all add `.max_items(n)` /
`.unlimited("why")` (trait `BulkEndpoint`, one required) and are always one transaction
([bulk.md](bulk.md)).

`attach`, `detach` and `sync` (only on a `.through(..)` resource, "Many-to-many" in [relations.md](relations.md)) have the `Endpoint`
methods, `.before_link(f)` / `.after_link(f)` and their `_event` forms, `.max_ids(n)` (attach and
sync; 1 to 1000, default 100), and `.invalidate_cache()` / `.skip_cache_invalidation(why)`. They
are always one transaction.

A hook has the slot's name (`.before_insert(f)`); an event adds `_event`
(`.before_insert_event(f)`, `.after_commit_event(f)`).

**Calling a method twice:** list methods (`fillable`, `must_exist`, `filter`, `include`,
`sortable`, `fields`, `where_eq`, `middleware`, hooks, events) append in call order. Scalar
methods (`view`, `validation`, `form`, `per_page`, `max_per_page`, `default_sort`, `touch`,
`timestamps`) replace, so the last call wins.

**Presets** are your own functions that take `&mut` an endpoint and set what several endpoints
share. `.with(preset)` runs one, in the chain:

```rust
// src/shared.rs
pub const PAGINATE_DEFAULTS: PerPage = PerPage { default: 10, min: 1, max: 100 };

pub fn write(endpoint: &mut impl WriteEndpoint) {             // insert, update and patch
    endpoint.transaction().reject_unknown();
}

pub fn admin_only(endpoint: &mut impl Endpoint<State = AppState>) {   // every endpoint type
    endpoint.middleware(middlewares::admin());
}

// a whole resource in one call (golden/src/shared.rs): insert, list, show, update, patch, admin-only delete
pub fn crud(api: &mut Api, path: &'static str, table: &'static Table, form: Form) { .. }

// src/tables/posts.rs
posts.insert().with(write).fillable(FIELDS).must_exist(AUTHOR);
posts.paginate(PAGINATE_DEFAULTS).per_page(20).max_per_page(50);    // the shared rules, two values changed
posts.delete().with(admin_only);

// src/tables/tags.rs
pub fn tags(api: &mut Api) {
    let form = Form::new().fillable([NAME]).validation(Rules::new().field(NAME, [required()]));
    crud(api, "tags", &TABLE, form);
}
```

- A preset that takes `&mut impl WriteEndpoint` works on insert, update and patch; `.with(write)`
  on a read endpoint does not compile.
- A preset that needs an argument is a closure: `.with(|e| e.fillable(fields))`.
- Presets belong to your project, not to Kervan. Read the preset's body to see what it does; a
  later line on the endpoint can still change any scalar setting.
- The traits (`Endpoint`, `ReadEndpoint`, `ScopedEndpoint`, `WriteEndpoint`, `BulkEndpoint`)
  are in `kervan::prelude`.
- `.reject_unknown()` is one-way: once on, a later `.form(..)` keeps it on, so call order does
  not matter.

Resource-level settings apply to every endpoint of the resource, and endpoints cannot override
them. Write them right after the `api.resource(..)` line:

- `users.id_param("user_id")` renames the `{id}` path parameter.
- `users.middleware(f)` runs `f` first on every endpoint ("Middlewares" in [hooks.md](hooks.md)).
- `posts.soft_delete(DELETED_AT)` turns on soft delete for the whole resource ("Soft delete" in this file).
- `user_posts.under(Parent::new(..))` nests the resource under a parent ("Nested resources" in this file).
- `post_tags.through(RELATION)` makes the resource the rows linked to its parent over a pivot
  table, with `attach`, `detach` and `sync` ("Many-to-many" in [relations.md](relations.md)).
- `users.view(View)` is the default output shape; an endpoint's `.view(..)` replaces it
  ("Views" in this file).

**`.where_eq(column, value)`** adds `column = value` to the base query of every request of that
endpoint, next to the soft delete and parent filters. The client cannot remove it, and a row
outside it is a 404 on show, update, patch and delete:

```rust
posts.paginate(PAGINATE_DEFAULTS).where_eq(PUBLISHED, true);   // drafts are not listed
posts.show().where_eq(PUBLISHED, true);                        // a draft is a 404
```

The column must belong to the resource table and the value must have its type, checked at
startup (`KERVAN-E024`). The value is a constant; a condition that depends on the request
(the user, a header) belongs in the table's row scope ("Row scopes" in [access.md](access.md)), or in a `before_query`
hook when only one endpoint needs it.

## Handler flows (`kervan::handlers::*`; the steps `--explain` prints and `x-kervan-steps` records)

```
insert:   [parents.check] → form.fillable → [▸authorize] → form.validate → [nested.check] → [form.bind_parent] → [form.references] → [form.timestamps] → [form.key] → ▸before_insert
          → [nested.<has_one>] → action.insert → [nested.<has_many / through>] → ▸after_insert → 201   (nested.*: nested-writes.md)
paginate: query.parse → query.base → ▸before_query → [▸scope] → query.paginate (q, sort, pk; COUNT + LIMIT, or LIMIT + 1 with without_total) → [include.load] → ▸after_query → [view] → 200
cursor_paginate: query.parse → query.base → ▸before_query → [▸scope] → query.cursor (q, order, pk; cursor checked → WHERE beyond it; LIMIT + 1) → [include.load] → ▸after_query → [view] → 200
list_all: query.parse → query.base → ▸before_query → [▸scope] → query.all (q, sort, pk) → [include.load] → ▸after_query → [view] → 200
show:     query.parse → query.base → ▸before_query → [▸scope] → query.find (q; 404) → [include.load] → ▸after_query → [view] → 200
search:   query.parse (text, [q]) → query.base → ▸before_query → [▸scope] → search.engine (text + keys + q + scope → ids, total; 503) → query.fetch (pk IN ids AND q) → [include.load] → ▸after_query → [view] → [search.highlight] → 200
update:   query.base → ▸before_query → [▸scope] → query.find(404) → [precondition.check] → ▸after_query → form.fillable → form.validate
          → [nested.check] → [form.references] → [form.touch] → ▸before_update → [nested.<has_one>] → action.update
          → [nested.<has_many / through>] → ▸after_update → 200   (with .nested: [nested.<name>.input] and the created rows' policies before form.validate)
put_nested (resource.put_nested(n), PUT /{path}/{id}/<body key>): the update flow with no fillable columns
patch:    same as update, with ▸before_patch / ▸after_patch; form.validate runs the rules on item + form
delete:   query.base → ▸before_query → [▸scope] → query.find(404) → [precondition.check] → ▸after_query → ▸before_delete → action.delete → ▸after_delete → 204
force_delete: same as delete; query.base includes soft-deleted rows and action.delete is always a DELETE
bulk_insert (bulk.md): [parents.check] → bulk.items → for every item: form.fillable → form.validate → [form.bind_parent]
          → [form.references] → [form.timestamps] (any item fails: 400, nothing written)
          → for every item: ▸before_insert → action.insert → ▸after_insert → [view] → 201 { data }
bulk_patch (bulk.md): [parents.check] → bulk.ids → query.base (pk IN ids) → [▸scope] → query.find (every id; 404 + params.missing)
          → form.fillable (set) → for every row: form.validate (row + set) (any row fails: 400) → [form.references] → [form.touch]
          → for every row: ▸before_patch → action.update → ▸after_patch → [view] → 200 { data }
bulk_delete (bulk.md): [parents.check] → bulk.ids → query.base → [▸scope] → query.find (every id; 404 + params.missing)
          → for every row: ▸before_delete → action.delete → ▸after_delete → 200 { deleted }
bulk_force_delete (bulk.md): same as bulk_delete; query.base includes soft-deleted rows and action.delete is always a DELETE
          (the bulk endpoints always open a transaction; their per-item steps repeat once per item)
attach, detach, sync ("Many-to-many" in relations.md): parents.check → link.ids → link.current (the linked rows the client may see)
          → [▸scope] → ▸before_link → link.check (attach ids exist and are visible; 400) → link.write (pivot rows) → ▸after_link
          → 200 { attached } / 204 / 200 { attached, detached }
          (every handler of a nested resource starts with parents.check)
          (every endpoint that returns rows ends with [view] when a view or an app map applies)
          (query.base holds the parent link, the soft delete filter and every .where_eq)
          (▸scope is the table's `api.scope(..)`, added after the hooks; parents.check and
           include.load run the scopes of their tables too; "Row scopes" in access.md)
wrapper:  ▸middleware (resource, then endpoint) → [transaction.open] … handler …
          → [transaction.commit | transaction.rollback] → [cache.invalidate] → [search.sync] → after_commit events
          → [etag.not_modified] (a GET whose If-None-Match matches the ETag → 304; concurrency.md)
```

- `form.validate` runs your rules **and** the column type checks. All errors come back at once.
- Insert and update answer with the stored row, defaults included (`RETURNING`; on MySQL the
  row is read back in the same transaction).
- An update with an empty form runs no SQL and returns the row unchanged.
- Paginate and list_all order by the client's `sort` (or `default_sort`), then always by the
  primary key, so equal values never move between pages. NULLs come last on every backend.
  list_all rejects `page` and `per_page`.
- `update` (PUT) and `patch` (PATCH) both write only the fillable keys that were sent. The
  difference is validation:
  - `update` runs the rules on the sent fields, so a `required` field must be sent every time.
  - `patch` runs the rules on the stored row with the sent fields on top, so a client can send
    `{"age": 40}` alone. Sending `null` replaces the stored value for validation too.
  - Column type checks run on the sent fields in both.

## Soft delete

Soft delete is a setting of the whole resource, written once. Every endpoint follows it; there
is nothing to repeat per endpoint, so no endpoint can forget it:

```rust
let posts = api.resource("posts", &TABLE);
posts.soft_delete(DELETED_AT);                               // nullable timestamp column (KERVAN-E017)
posts.delete();                                              // UPDATE SET deleted_at = now()
posts.force_delete().with(admin_only);                       // DELETE .../{id}/force: removes the row
```

| Endpoint | With `soft_delete` |
|---|---|
| paginate, list_all, show | `deleted_at IS NULL` is added to `query.base`, before your hooks |
| update, patch | a soft-deleted row is a 404 |
| delete | sets `deleted_at` (a second delete is a 404); `after_delete` sees the stored row with `deleted_at` set |
| force_delete | finds the row, deleted or not, and runs a real `DELETE` |
| includes of this table, from any resource | deleted related rows never come |
| `.with_trashed()` | opens `?trashed=true` on a read endpoint: deleted rows are listed too |

- `force_delete` or `bulk_force_delete` without `soft_delete` is a build error (`KERVAN-E013`):
  `delete` and `bulk_delete` already delete for real.
- The filter is only in Kervan's own `query.base`. A `SelectQuery` you build in a hook sees every
  row: add `.where_null(posts::DELETED_AT)?` yourself when you mean live rows. Do not replace
  `ctx.query` in a `before_query` hook; add conditions to it.
- Do not put the soft delete column in `fillable`; clients could hide or restore rows.
- A soft-deleted row still exists, so foreign keys still point at it (golden
  `refuse_if_user_has_posts` counts deleted posts on purpose).

## Nested resources: `.under(Parent)`

```rust
// src/tables/posts.rs → /api/users/{user_id}/posts and /api/users/{user_id}/posts/{id}
pub fn user_posts(api: &mut Api) {
    let user_posts = api.resource("posts", &TABLE);
    user_posts.under(Parent::new("users", users::ID).param("user_id").link(USER_ID));
    user_posts.soft_delete(DELETED_AT);
    user_posts.insert().fillable(FIELDS).validation(validation());   // FIELDS does NOT have user_id
    user_posts.paginate(PAGINATE_DEFAULTS);   // the posts scope ("Row scopes" in access.md) hides drafts here too
}

// src/lib.rs: published like any other table
tables::user_posts(&mut api);
```

Only `.under(..)` nests a table. A relation or a foreign key never does: you decide which tables
are published under which, and the database does not.

`Parent::new(segment, parent_key).param(name).link(column_of_next_level)`. `param` and `link`
are required (`KERVAN-E018`). Every endpoint of the resource then does three things:

1. `parents.check` (first handler step, after middlewares): `users.id = {user_id}` must exist,
   or the response is `404 item.not_found` (`{"table": "users"}`). A non-numeric id for
   a numeric key returns `400 param.unacceptable`.
2. `query.base` adds `posts.user_id = {user_id}`: another user's post is a 404 on show, update,
   patch and delete, and is not listed.
3. Insert sets `posts.user_id` from the URL (`form.bind_parent`).

- The link column must not be fillable or have rules on a write endpoint of the nested
  resource (`KERVAN-E019`). Use a field list without it.
- Several levels: call `.under(..)` once per level, outermost first. Each inner parent must
  belong to the outer one (`posts.user_id = {user_id}` is checked too).
  ```rust
  comments.under(Parent::new("users", users::ID).param("user_id").link(posts::USER_ID));
  comments.under(Parent::new("posts", posts::ID).param("post_id").link(comments::POST_ID).soft_delete(posts::DELETED_AT));
  ```
- `Parent::from_relation(POSTS, "users").param("user_id")` takes the key and link from a
  `has_many` relation you wrote ("Relations" in [relations.md](relations.md)). It is still your line of code that nests the table.
  It also takes the relation's fixed conditions (`.where_eq(notes::TARGET_TYPE, "posts")`):
  reads filter on them, insert sets them, and they must not be fillable or have rules
  (`KERVAN-E019`). See "Shared tables" in [relations.md](relations.md).
- `.soft_delete(col)` on a `Parent` turns a soft-deleted parent into a 404.
- Hooks read the parent id with `ctx.req.param("user_id")`. The parent row is not in the context;
  query it if you need it.
- The same table can be published at the top level and nested; these are two
  `api.resource(..)` lines, usually two functions in the table's file.

## Views: hidden columns and output maps

```rust
// src/shared.rs: posts show their author through it too
pub fn public_user() -> View {
    View::new(&users::TABLE).hide([users::EMAIL]).map(add_display_name)
}

fn add_display_name(mut record: Record, _req: &Request) -> Result<Record, Halt> {   // sync, no queries
    let name = record.require_str(users::NAME)?.to_string();
    record.set_extra("display_name", name);
    Ok(record)
}

// usage
users.view(public_user());                                     // every endpoint of users with rows
users.show().view(View::raw(&users::TABLE));                   // this one: the row as stored
api.map_records(sign);                                         // app-wide, every endpoint
api.map_records_for([EndpointKind::Paginate], mark);           // app-wide, these kinds
```

- Order, always: `view.map(..)` in order → `api.map_records(..)` in order → `view.hide(..)`.
  Hidden columns go last, so a map cannot bring one back.
- The view runs on the response only, after every hook. Hooks, events and
  `after_commit_event` see the raw row, hidden columns included.
- The `view` step is the last step of the handler, inside the transaction when there is one. A
  map that returns `Err` is the response. **On a write without `.transaction()` the row is
  already written** when the map fails (`POST` answers 403 and the row stays); with
  `.transaction()` the write is rolled back. Check rows in a `before_*` hook instead.
- A hidden column never comes back: not from a map (`row.set(EMAIL, ..)` or
  `row.set_extra("email", ..)`), not from `?fields=`. A field a map adds is not a column:
  `?fields=` never removes it, and naming it in `?fields=` is `400 fields.unknown`.
- App maps (`map_records`, `map_records_for(kinds)`) also run on included rows, with the kind of
  the endpoint that loads them (`map_records_for([Paginate], f)` reaches `?with=author` rows on
  a paginate endpoint, not on show).
- `endpoint.view(v)` replaces the resource's view (`View::raw(&T)` on show = every column, no
  view map). An auth's password column is hidden on every view of its table, raw included.
- `.document_field(name, ty)` / `.document_nullable_field(..)`: the field in the OpenAPI row
  schema ("Added by a view map."); the schema name lists hidden columns and maps
  (`users.without_email.add_display_name..`) and ends in `.partial` when a map runs. A
  documented name that is a column, or documented twice, is `KERVAN-E034`.
- `View::new(&OTHER::TABLE)` on a resource is a build error (`KERVAN-E021`). Hiding a column of
  another table is `KERVAN-E010`.
- Views are values: `public().map(more)` and `a.extend(b)` build new ones.
- `.view` exists on insert, upsert, update, patch, show, paginate, cursor_paginate, list_all,
  search, bulk_insert and bulk_patch. Delete, force_delete, bulk_delete and link endpoints
  return no rows.
- Every line above is checked by `crates/kervan/tests/integration/view_reference.rs` on every
  backend; the website's "Views" page has the examples.

## Custom routes (`kervan::route`)

```rust
use kervan::prelude::*;            // brings the `route` module: route::get/post/put/patch/delete

api.route(route::get("/health")).handler(check);                              // /api/health
api.route(route::post("/login")).middleware(rate_limit).handler(login);       // /api/login
users.route(route::get("/stats")).handler(stats);                             // /api/users/stats
users.route(route::post("/{id}/activate")).transaction().handler(activate);
media.route(route::post("/")).handler(upload);                                // /api/media (no trailing /)

pub async fn stats(ctx: RequestCtx) -> Result<Response, Halt> {
    let total = ctx.db.count(&SelectQuery::new(&users::TABLE)).await?;
    Ok(Response::ok(json!({ "total": total })))
}
```

- A resource route's path is added after the resource path. `"/"` is the resource path itself:
  `media.route(route::post("/"))` serves `POST /api/media`, not `/api/media/`. Use it when the
  resource's own path needs a handler, such as a multipart upload. Next to `.insert()` (also
  `POST /api/media`) it is `KERVAN-E030`. An empty path `""` is `KERVAN-E003`.
- The handler is `async fn(ctx: RequestCtx) -> Result<Response, Halt>`. It has the same context as
  middlewares. A route statement without `.handler(..)` is `KERVAN-E035` at startup.
- The wrapper works as for built-in endpoints:
  - Middlewares run first, the resource's before the route's.
  - `.transaction()` commits below 400 and rolls back otherwise.
  - A panic becomes a 500.
  - `--explain` shows `▸ handler <path::to::fn>`.
- Nothing of a built-in endpoint runs in a custom handler: no parent check, soft delete filter,
  validation or view. Call what you need yourself (`ctx.db`, `kervan::form`).
- `ctx.endpoint` is `Some(EndpointInfo)` on a resource's custom route and `None` on
  `api.route(..)`.
- A path must start with `/`; `{param}` segments work (`ctx.req.param("id")`). A fixed segment
  wins over `{id}`, so `/stats` and `/{id}` coexist. A real conflict is `KERVAN-E030`.
- The functions live in the `route` module because `delete` and `patch` are already endpoint
  methods of a resource.

## Upsert: `PUT /{path}`

```rust
// golden/src/tables/tags.rs: PUT /api/tags {"name": "rust"} → the tag with that name
tags.upsert()
    .fillable([NAME])
    .validation(Rules::new().field(NAME, [required(), min(2), max(50)]))
    .conflict_on([NAME]);                    // the columns that find the existing row
```

- One atomic statement: `INSERT .. ON CONFLICT (conflict columns) DO UPDATE SET <the other sent
  fillable columns> RETURNING *`. A new row is `201`, an existing one `200`.
- MySQL has no `ON CONFLICT .. RETURNING`: Kervan locks the row (`SELECT .. FOR UPDATE`), then
  updates it or inserts, in one transaction. When two requests insert the same row at once, the
  loser retries once and updates the winner's row. If that still fails, or MySQL reports a
  deadlock inside your `.transaction()`, the answer is
  `409 conflict.busy` ("Another request changed this item at the same time. Try again.").
- The database must have a **unique index or constraint on exactly the conflict columns**
  (`name VARCHAR(50) NOT NULL UNIQUE`). Kervan cannot see indexes: without one the statement
  fails with a 500, and the log says why.
- On a table with a row scope ("Row scopes" in [access.md](access.md)), an upsert needs `.unscoped("why")` (`KERVAN-E084`): it finds
  the row it overwrites by the conflict columns, not by a query, so the scope cannot guard it.
  Guard it in `before_upsert` (e.g. set the owner column from the session and put it in the
  conflict columns), then write why.
- `.conflict_on([..])` is required and its columns must be fillable (`KERVAN-E036`). Every
  request must send them, not null: otherwise `400 validation` with `required` on the missing column.
- Columns not sent keep their stored value on update. With `.timestamps(created, updated)`, a new
  row gets both; an updated row gets `updated` and keeps `created`.
- Flow: `form.fillable → form.validate → form.conflict → [form.references] → [form.timestamps]
  → ▸before_upsert → query.exists → action.upsert → ▸after_upsert → [view]`. The hooks take
  `BeforeInsert` / `AfterInsert`; `ctx.endpoint.kind` is `EndpointKind::Upsert`.
- `query.exists` decides 200 or 201. With `.transaction()` it runs in the same transaction as the
  statement; without one, a racing request can make only the status wrong, never the row.
- Not on a resource with `soft_delete` or `.under(..)` (`KERVAN-E037`): the conflict columns
  find any row of the table, so a deleted row, or another parent's row, would be updated.
