+++
title = "Views"
description = "The shape of a row in the response: every View method one by one, app maps, the order they run in, what comes back, and every error."
+++

A row comes out of the database with every column. A **view** decides what the client sees of
it: which columns stay hidden and which fields are added. It runs on the response only, after
every hook, so hooks and events always see the full row.

This page shows a view, then describes every `View` method and the app's maps one by one, with
requests and the answers they get, then lists every error.

Every example on this page is also a test (`crates/kervan/tests/integration/view_reference.rs`)
that runs on SQLite, PostgreSQL and MySQL, so the answers shown are what Kervan does.

## A view

The golden project shows users without their email, and adds a display name:

```rust golden=src/shared.rs#public_user
```

A view is for one table. It is a plain value: build it in a function, and use it wherever that
table's rows go out (its own endpoints, and includes from other tables).

## The example

The examples use the `users` table (`id`, `email`, `name`, `age`, `created_at`, `updated_at`)
with two rows, Ada (`ada@x.io`, 36) and Grace (`grace@y.io`, no age), and a post "Rust" by Ada.

```rust
fn public_user() -> View {
    View::new(&users::TABLE)
        .hide([users::EMAIL, users::CREATED_AT, users::UPDATED_AT])
        .map(add_initial)   // adds "initial" and "maps": ["view"]
        .map(leak_email)    // tries to put the email back
        .document_field("initial", ColumnType::Text)
}

fn add_initial(mut row: Record, _req: &Request) -> Result<Record, Halt> {
    let initial: String = row.require_str(users::NAME)?.chars().take(1).collect();
    row.set_extra("initial", initial);
    row.set_extra("maps", json!(["view"]));
    Ok(row)
}

fn leak_email(mut row: Record, _req: &Request) -> Result<Record, Halt> {
    row.set(users::EMAIL, "leaked@x.io");
    row.set_extra("email", "leaked@x.io");
    Ok(row)
}

/// The app's map: adds "app" to "maps", and who asked (the `x-user` header).
fn app_map(mut row: Record, req: &Request) -> Result<Record, Halt> { .. }
/// Only on paginate endpoints.
fn mark_listed(mut row: Record, _req: &Request) -> Result<Record, Halt> { .. }   // "listed": true

api.map_records(app_map);
api.map_records_for([EndpointKind::Paginate], mark_listed);

let users = api.resource("users", &users::TABLE);
users.view(public_user());
users.show().after_query(email_domain);   // reads the email, adds "email_domain"
users.paginate(PAGINATE).fields([users::ID, users::NAME, users::EMAIL]);
users.insert().fillable([..]).view(View::new(&users::TABLE).map(refuse_banned));
users.update().fillable([..]).transaction().view(View::new(&users::TABLE).map(refuse_banned));

let raw = api.resource("raw_users", &users::TABLE);
raw.view(public_user());
raw.show().view(View::raw(&users::TABLE));

posts.show().include(POST_AUTHOR, public_user());
posts.paginate(PAGINATE).include(POST_AUTHOR, public_user());
```

`GET /api/users/1` answers:

```json
{"id":1,"name":"Ada","age":36,"email_domain":"x.io","initial":"A","maps":["view","app"]}
```

Every rule of this page is in that answer:

- `email`, `created_at` and `updated_at` are hidden, although `leak_email` set `email` again.
- `email_domain` is there: the `after_query` hook ran before the view and could still read the
  email.
- `initial` comes from the view's map. `maps` shows the order: first the view's maps, then the
  app's.

## How to read the entries

- **Request** is the path and query a client sends.
- **Answer** is the response body, or the part of it the line names, as JSON.

## The order

Every row that goes out takes these steps, always in this order:

1. The view's maps, in the order they were added.
2. The app's maps (`api.map_records`, and `api.map_records_for` for this endpoint kind), in
   the order they were added.
3. The view's hidden columns are removed.
4. With `?fields=`, the columns the client did not pick are removed.

Hidden columns go after every map, so no map can bring one back by accident. A field a map adds
is not a column, so `?fields=` never removes it.

The view is the last step of the handler, after every hook. `before_*` and `after_*` hooks,
events and `after_commit_event` see the row as stored, hidden columns included.

## `View::new(&TABLE)`, `View::raw(&TABLE)`

```rust
View::new(&users::TABLE)    // a view of users that changes nothing yet
View::raw(&users::TABLE)    // the same: says "the row as stored" on purpose
```

Both make a view of one table that shows every column. Use `View::raw` where you mean "nothing
hidden", so a reader sees it was chosen, not forgotten. The table must be the one the resource
or include publishes (`KERVAN-E021`).

| Request | Answer |
|---|---|
| `GET /api/raw_users/1` | `{"id":1,"email":"ada@x.io","name":"Ada","age":36,"created_at":null,"updated_at":null}` |

`raw_users` has `public_user()` as its resource view, but its `show` sets `View::raw`, which
replaces it: every column comes, and no view map runs. The app's maps still run, but `app_map`
only adds to `maps`, which this row does not have.

## `.hide([..])`

```rust
View::new(&users::TABLE).hide([users::EMAIL, users::CREATED_AT, users::UPDATED_AT])
```

Removes these columns from every row the view shows. Calling it again adds columns. The columns
must belong to the view's table (`KERVAN-E010`).

| Request | Answer |
|---|---|
| `GET /api/users/1` | `{"id":1,"name":"Ada","age":36,"email_domain":"x.io","initial":"A","maps":["view","app"]}` |
| `GET /api/users?fields=name,email` | first row: `{"name":"Ada","initial":"A","maps":["view","app"],"listed":true}` |

- A hidden column never comes, whatever the client picks with `?fields=` (the second line) and
  whatever a map writes, as a column (`row.set`) or as an extra field with the same name
  (`row.set_extra("email", ..)`).
- `hide` only shapes the response. To keep a column out of what clients may write, leave it out
  of `fillable`. To keep rows out, use a [row scope](../03-business-logic/09-row-scopes.md).
- An [auth](../03-business-logic/05-authentication.md)'s password column is hidden on every view
  of its table, `View::raw` included, without a `hide`.

## `.map(f)`

```rust
View::new(&users::TABLE).map(add_initial).map(leak_email)
```

Changes each row. A map is a plain, synchronous function:

```rust
fn add_initial(mut row: Record, req: &Request) -> Result<Record, Halt>
```

- It gets the row and the request, and returns the row. Read it with `require_str`, `opt_i64`
  and the other [readers](#reading-rows-in-code); add a field with `set_extra("name", value)`.
- It cannot run queries; that is on purpose. Load what you need in a hook, which can query and
  can write it into the row, or use an [include](05-includes.md).
- Maps run in the order they were added. Each one gets the row the previous one returned.
- `.map` adds; it never replaces the maps already there.

If a map returns an error, that error is the response:

```rust
fn refuse_banned(row: Record, _req: &Request) -> Result<Record, Halt> {
    if row.require_str(users::NAME)? == "Banned" {
        return Err(ApiError::forbidden("user.banned", "This user is banned.").into());
    }
    Ok(row)
}
```

| Request | Answer |
|---|---|
| `POST /api/users` `{"email":"b@x.io","name":"Banned"}` | `403 {"code":"user.banned","message":"This user is banned.","params":{}}`, **and the row is written** |
| `PUT /api/users/1` `{"name":"Banned"}` (with `.transaction()`) | `403 {"code":"user.banned","message":"This user is banned.","params":{}}`, and Ada keeps her name |

The view runs after the write. Without a transaction the write has already happened when the
map fails, so the client gets an error for a row that is stored. With `.transaction()`, the
error rolls the write back. A map that can fail on a write endpoint belongs in a transaction;
better, check the row in a `before_*` hook, before anything is written.

## `.document_field(name, type)`, `.document_nullable_field(name, type)`

```rust
View::new(&users::TABLE).map(add_initial).document_field("initial", ColumnType::Text)
```

Writes a field a map adds into the [OpenAPI document](../05-api-and-clients/01-openapi-and-docs-ui.md).
Kervan cannot look inside a map, so without this line the field is not in the schema, and a
generated client does not know about it. Use `document_nullable_field` for a field that can be
`null`. It changes nothing in the response.

In the example, the schema of a users row is named
`users.without_email_created_at_updated_at.add_initial.leak_email.app_map.partial` and has the
properties `id`, `name`, `age` and `initial`:

- Hidden columns are not there, and the name says which ones are hidden.
- `initial` is there, described as "Added by a view map."
- The name lists every map, and ends in `.partial`: a map may add or remove keys, so Kervan
  does not promise that every column is present.

The name may not be a column of the table, or be documented twice (`KERVAN-E034`).

## `.extend(other)`

```rust
fn admin_user() -> View { public_user().map(add_last_login) }
fn merged() -> View { public_user().extend(audit_fields()) }
```

Adds the other view's hidden columns, maps and documented fields after this view's. Together
with `.map` and `.hide`, which also return a new view, this is how views are built from views.
Both views should be of the same table.

## Where a view applies

```rust
users.view(public_user());                         // every endpoint of users that returns rows
users.show().view(View::raw(&users::TABLE));       // this endpoint only: replaces the resource's
posts.show().include(AUTHOR, public_user());       // the rows of an include
```

| Where | What it sets |
|---|---|
| `resource.view(v)` | the view of every endpoint of the resource that returns rows |
| `endpoint.view(v)` | the view of this endpoint; it replaces the resource's, it does not add to it |
| `Include::new(relation, v)` | the view of the related rows; required |

`.view` exists on `insert`, `upsert`, `update`, `patch`, `show`, `paginate`, `cursor_paginate`,
`list_all`, `search`, `bulk_insert` and `bulk_patch`. `delete`, `force_delete`, `bulk_delete`
and the link endpoints return no rows, so they have none. An endpoint without a view (and a
resource without one) shows the row as stored.

An [include](05-includes.md) always names its view, so a review shows what a related row
reveals:

| Request | Answer |
|---|---|
| `GET /api/posts/1?with=author` | `"author":{"id":1,"name":"Ada","age":36,"initial":"A","maps":["view","app"]}` |

## Maps for the whole app

Some fields belong on every row, such as a signed URL or a link. Write them once:

```rust
api.map_records(app_map);                                    // every endpoint
api.map_records_for([EndpointKind::Paginate], mark_listed);  // only these endpoint kinds
```

An app map has the same signature as a view map, and runs after the view's maps and before the
hidden columns are removed. It runs on the rows of includes too, with the kinds of the
endpoint that loads them.

| Request | Answer |
|---|---|
| `GET /api/users?fields=id` | first row: `{"id":1,"initial":"A","maps":["view","app"],"listed":true}` |
| `GET /api/users/2` with the header `x-user: 7` | `{"id":2,"name":"Grace","age":null,"email_domain":"y.io","initial":"G","maps":["view","app"],"seen_by":"7"}` |
| `GET /api/posts?with=author` | first row: `{"id":1,"title":"Rust","user_id":1,"deleted_at":null,"author":{"id":1,"name":"Ada","age":36,"initial":"A","maps":["view","app"],"listed":true},"listed":true}` |

- `listed` comes on the paginate endpoints only, and on the author included by a paginate
  endpoint too.
- `seen_by` reads the request: a map can use its headers, or what a middleware put on it.
- The first line picks only `id`, but `initial`, `maps` and `listed` stay: they are not
  columns.

## Fields a map adds and `?fields=`

A field a map adds is not a column, so the client cannot pick it, and picking never removes
it:

| Request | Answer |
|---|---|
| `GET /api/users?fields=id` | first row: `{"id":1,"initial":"A","maps":["view","app"],"listed":true}` |
| `GET /api/users?fields=id,initial` | ``400 {"code":"fields.unknown","message":"`fields` names a column the table does not have.","params":{}}`` |

## Reading rows in code

Maps and hooks get a `Record`. Its readers never invent a default:

| Read | Missing or null | Wrong type |
|---|---|---|
| `get(col)` | `None` | the raw value |
| `opt_str`, `opt_i64`, `opt_f64`, `opt_bool` | `Ok(None)` | error (500) |
| `require_str`, `require_i64`, `require_f64`, `require_bool` | error (500) | error (500) |

`set(col, value)`, `remove(col)` and `set_extra("name", value)` write. `set_extra` adds a field
that is for the response only; if one ends up in a form, the write refuses to run.

### Typed rows

With a `[structs]` section in `kervan.toml`, `kervan schema pull` adds a struct for the row and
one for the form to each table file:

```toml
[structs]
users = "User"
```

```rust
let user: User = ctx.item.read()?;          // every column typed; nullable → Option<T>
let sent: UserForm = ctx.form.read()?;      // every field Option: None = not sent
```

The plural to singular name is never guessed, so you write it. See
[schema and relations](02-schema-and-relations.md).

## `--explain`

`kervan routes --explain` shows each endpoint's output step: the hidden columns, the view's
maps and the app's maps by name. The golden project's `GET /api/users`:

```text
     4  view                    hide: email · map: golden::shared::add_display_name
```

An include shows its view in its own step, in brackets:
`author (posts.user_id → users.id) [hide: email · map: golden::shared::add_display_name]`.

## Errors

A view that cannot work stops the app at startup:

| Code | When | Message |
|---|---|---|
| `KERVAN-E021` | the view is of another table than the resource | view: the view is for table posts, but this resource publishes users. |
| `KERVAN-E010` | a hidden column of another table | view.hide: posts.title does not belong to table users. |
| `KERVAN-E034` | a documented field that is a column of the table | view.document_field: `name` is a column of users; columns are documented already. |
| `KERVAN-E034` | a field documented twice | view.document_field: `initial` is documented twice. |

At request time, a view has no errors of its own: a map's error is the response, with the
map's status and code.
