+++
title = "Nested writes"
description = "Write a row and its related rows in one request, on create and on update: server keys, positions, row hooks, your own body shape. One transaction, each table's own rules."
+++

A client creates a post and, in the same form, picks its tags, adds two comments and types a new
author. Without nested writes that is four or five requests, and the third one can fail after
the first two were written. With `.nested(..)` on the insert, update or patch endpoint it is one
request and one transaction: every row is written, or none is.

```json
POST /api/posts
{
  "title": "Hello",
  "author": { "name": "Ada", "email": "ada@example.com" },
  "comments": [{ "body": "First!" }],
  "tags": [1, 2]
}
```

Nothing is guessed. A relation is written only when the endpoint names it with `.nested(..)`,
only in the modes you name, and a new related row takes only the columns you list.

Real tables rarely take rows as the client sends them: a uuid key the server makes, a
`sort_order`, a tenant column from the signed-in user, a body shaped for the screen rather than
for the table. Every step has a place for your own code: [server values and row
hooks](#server-values-and-row-hooks), [your own body shape](#your-own-body-shape-input), and the
endpoint's own hooks see the related rows before they are written.

`Nested` is generic over your app state (its hooks get `ctx.state`). Give it a short name once,
next to your `AppState`:

```rust golden=src/app.rs#nested_aliases
```

## Linking tags when a post is created

The golden project lets `POST /posts` (and `PATCH /posts/{id}`, below) link existing tags:

```rust golden=src/tables/posts.rs#posts_nested
```

```rust golden=src/tables/posts.rs#posts_insert
```

`POST /api/posts` with `"tags": [3, 1]` writes the post, then one `post_tags` row per tag, and
answers `201` with the post and the linked tags:

```json
{ "id": 12, "title": "Hello", ..., "tags": [{ "id": 3, "name": "web" }, { "id": 1, "name": "rust" }] }
```

A tag that does not exist, or that the client may not see, is a `400` on `tags` and nothing is
written: not the post either.

## The three kinds

The body key is the relation's name. The second argument is the view that shapes the written
rows in the response. It is required, like in [includes](05-includes.md), so the columns a
response shows are always visible in review.

```rust
posts.insert()
    .fillable([posts::TITLE])
    .nested(
        Nested::has_one(POST_AUTHOR, views::public_user())   // posts.user_id → users.id
            .create([users::NAME, users::EMAIL])              // {"author": {"name": .., "email": ..}}
            .or_link()                                        // or {"author": {"id": 5}}
            .validation(Rules::new().field(users::EMAIL, [required(), email()])),
    )
    .nested(
        Nested::has_many(POST_COMMENTS, View::raw(&comments::TABLE))   // posts.id ← comments.post_id
            .create([comments::BODY])                                  // {"comments": [{"body": ..}]}
            .max_items(20),
    )
    .nested(Nested::through(POST_TAGS, View::raw(&tags::TABLE)).link().max_items(5)); // {"tags": [1, 2]}
```

This setup is the one the test suite runs (`crates/kervan/tests/integration/nested_writes.rs`).

| Kind | Modes | Body | When it is written |
|---|---|---|---|
| `Nested::has_one` | `.create([..])`, `.link()`, or both: `.create([..]).or_link()` | an object. With link, an object with only the related key (`{"id": 5}`) names an existing row | before the row; its key goes into the row's foreign key (`posts.user_id`) |
| `Nested::has_many` | `.create([..])`, with `.max_items(n)` | a list of objects, at most `n` | after the row; Kervan sets each foreign key (`comments.post_id`) |
| `Nested::through` | `.link()`, with `.max_items(n)` | a list of keys, at most `n`; a key sent twice is linked once | after the row: one pivot row per key |

More settings:

- `.validation(Rules)`: the rules of a new related row. Without it, only the column types are
  checked. Every rule column must be in `.create([..])`.
- `.timestamps(created, updated)`: sets both columns of a new related row to now.
- `.pivot_timestamps([..])` (through): pivot columns set to now on every link row, for a
  `NOT NULL created_at` like `post_tags` has. Other pivot columns get their database default.

## What the client can and cannot do

- A new related row takes **only** the columns in `.create([..])`. Any other key is a field error,
  even when the endpoint does not use `.reject_unknown()`: `{"author": {"role": "admin"}}` is
  `not_allowed` on `author.role`.
- The client never chooses the parent. A comment's `post_id` is set by Kervan; sending it is
  `not_allowed` on `comments.0.post_id`, and listing it in `.create([..])` stops the app at
  startup (`KERVAN-E124`).
- A relation's fixed columns ([shared tables](13-shared-tables.md)) are set by Kervan too:
  a new `notes` row through `has_many(..).where_eq(notes::TARGET_TYPE, "posts")` gets
  `target_type = 'posts'`, sending it is `not_allowed`, and listing it in `.create([..])` is
  `KERVAN-E124`. A through link writes `.pivot_where_eq(..)` values into each pivot row. A key
  to link must match the relation's `.where_eq(..)`; a row of another type is a `reference` error.
- A has_one can come one way only: sending both `author` and `user_id` is `prohibited` on
  `user_id`.
- A key to link must be a row the client may see: the related table's
  [row scope](../03-business-logic/09-row-scopes.md) and soft delete apply. Otherwise it is a
  `reference` error, as if the row did not exist. Linking never creates a row.
- `.reject_unknown()` does not refuse the relation names: they are part of the body.
- Only JSON bodies can nest. A form or multipart body sends the row's own fields only.

## Server values and row hooks

Each written row (for through: each pivot row, see `.pivot`) goes through these steps, all
optional, in this order:

| Method | What it does |
|---|---|
| `.key(Key::uuid_v7())` | makes the row's primary key, for keys the database does not generate. The key column may not be in `.create([..])`. |
| `.position(column)` | sets an integer column to the row's place in the body list: 0, 1, 2 … (a `sort_order`). Not on has_one. |
| `.before_each(hook)` | runs for each row just before it is written. `ctx.row` already has the client's columns, the parent link, fixed columns, timestamps, key and position. |
| `.before_write(hook)` | runs once with all the relation's rows (`ctx.rows`): change, reorder, add or drop rows. |
| `.after_write(hook)` | runs once the rows are written, with the rows as stored. |
| `.pivot(&TABLE)` | through only: write the pivot rows one by one, so `.key`, `.position` and the hooks apply to them (a pivot with its own `id` or `institution_id`). |

A server value is a plain assignment in a named function. A task's checklist, for example: uuid
keys, a `sort_order`, and the tenant column `org` from the signed-in user (`api.actor(..)`):

```rust
fn checklist() -> Nested {
    Nested::has_many(ITEMS, View::raw(&items::TABLE))
        .create([items::LABEL])
        .key(Key::uuid_v7())
        .position(items::SORT_ORDER)
        .before_each(stamp_item)
        .replace()
        .max_items(50)
}

async fn stamp_item(mut ctx: NestedRow) -> HookResult<NestedRow> {
    let user = ctx.req.require_actor::<User>()?;
    ctx.row.set(items::ORG, user.org.clone());
    Ok(ctx)
}
```

`{"checklist": [{"label": "Keys"}, {"label": "Meter"}]}` writes two rows with new uuids,
`sort_order` 0 and 1, the task's id in `task_id`, and the user's `org`.

`NestedRow` has `req`, `db`, `state`, `action` (`Create` or `Update`), `name`, `index` (the place
in the list), `parent` (the parent row, with its key) and `row`. `NestedRows` has `rows` instead
of `index` and `row`. To refuse one row, return `Err(ctx.field_error(column, code, text))`: the
client gets a `400 validation` on `checklist.3.label`. Any `Err` rolls the whole request back.

The parent's own key can be made the same way: `posts.insert().key(Key::uuid_v7())`.

## Your own body shape: `.input`

When the client sends something that is not a list of rows, `.input(hook)` reads it. The golden
posts take their notes as plain texts, `"notes": ["Check the dates", "Ask Ada"]`:

```rust golden=src/tables/posts.rs#posts_nested_notes
```

Kervan turns the body value into the hook's type first. That is any `serde` type that also
derives `schemars::JsonSchema`, such as `Vec<String>` or your own struct; the OpenAPI document
shows its schema. A value that does not fit is a `400 validation` with code `input` on `notes`.
The hook then gives the rows to create with `ctx.create(rows)`, or the keys to link with
`ctx.link(keys)`. It may also set the parent's columns with `ctx.parent.set(..)`, for an object
like `{"department_ids": [..], "employees_only": true}`. Everything else still runs on what it
gives: the rules, the column types, the policies, the link check and the row hooks.

## Updating: replace, append, sync

The same `.nested(..)` goes on `update()` and `patch()`. A relation the body does not send is
left alone. A relation it sends must say what happens to the rows already there:

```rust golden=src/tables/posts.rs#posts_patch_nested
```

| Mode | has_many | through |
|---|---|---|
| `.replace()` | the stored rows are removed (deleted, or soft-deleted when the table has soft delete), the sent ones created | the old links are removed, the sent ones written |
| `.append()` | the sent rows are added; the stored ones stay | the sent links are added; ones already there are skipped |
| `.sync()` | a sent row with its key (`{"id": 7, "label": "…"}`) updates that row; one without a key is created; a stored row the list leaves out is removed | not available |

`.sync()` keeps the keys of the rows that stay, so other tables pointing at them stay valid. A
key that is not a row of this parent is a `reference` error on `checklist.0.id`. A has_one on update
creates or links a row and sets the foreign key, as on insert; it takes no mode. Modes are
ignored on insert, so one definition serves both.

Before rows are removed, `.before_remove(hook)` gets them in `ctx.rows`. Clean up what points at
them, refuse with an `Err`, or keep a row by taking it out of `ctx.rows`.

A removed has_many row runs its table's `delete` policy rules, and a row `.sync()` updates runs
the `update` rules. A related table with a policy needs those rules (`KERVAN-E109` at startup).

### One relation on its own route

`resource.put_nested(nested)` adds `PUT /{path}/{id}/<body key>`, which writes only that relation:

```rust
fn residents() -> Nested {
    Nested::through(RESIDENTS, View::raw(&people::TABLE)).link().max_items(20)
}

tasks.put_nested(residents().replace()); // PUT /api/tasks/{id}/residents  {"residents": [1, 2]}
```

It is the update flow with no fillable columns: the row is found (row scope, soft delete,
If-Match), then the relation is written with its mode, policies and hooks. It returns the
endpoint, so you can add hooks and middleware.

### A different body key

`.body_key("resident_ids")` reads the relation from another body key. The response key stays the
relation's name.

## Validation: every error at once

The row's rules and each related row's rules run before anything is written, and the errors
come back together, each under its full path:

```json
{
  "code": "validation",
  "errors": {
    "title": [{ "code": "required", ... }],
    "author.email": [{ "code": "email", ... }],
    "comments.1.body": [{ "code": "required", ... }]
  }
}
```

| Field code | When |
|---|---|
| `object` | a has_one value, or a has_many item, is not an object |
| `array` | a has_many or through value is not a list |
| `max.items` | the list has more than `.max_items(n)` items |
| `not_allowed` | a key not in `.create([..])`, or a parent link column |
| `prohibited` | both the relation and its foreign key were sent |
| `reference` | a key to link is not a row the client may see; on `.sync()`, a key that is not a row of this parent |
| `input` | the value does not fit the `.input` hook's type |
| rules and `type.*` | as on any [validation](../03-business-logic/02-validation.md) |

The keys to link are checked only when every field is valid, so a broken body costs no query.

## Policies

Each new related row runs **its own table's** `create` rules (see
[policies](../03-business-logic/10-actor-and-policies.md)), on its own fields. A refusal is a
`403` and nothing is written. This holds even when the endpoint has `.skip_policy(..)`: that
skips the policy of the endpoint's own table only.

Linking does not ask the related table's policy: no row of it is written. The endpoint's own
policy runs on the body's fields, before any related row exists, so it does not see the foreign
key a has_one sets. Decide who may link what with the related table's scope (a client can link
only what it can see) or a `before_insert` hook.

At startup:

- a related table with a policy but no `create` rule is `KERVAN-E109`;
- a through relation whose pivot table has a policy is `KERVAN-E109` too: nested links do not
  run policies yet. Write those links with a [link endpoint](01-resources-and-endpoints.md#links-over-a-pivot-table).

## The endpoint's hooks and the response

Besides the row hooks above, the endpoint's own hooks see the related rows. `before_insert`,
`before_update` and `before_patch` get the row's form (a has_one foreign key is not in it yet)
and the related input, which they may change before it is written:

```rust
async fn drop_empty(mut ctx: BeforeInsert) -> HookResult<BeforeInsert> {
    if let Some(rows) = ctx.nested_rows_mut("checklist") {
        rows.retain(|row| row.opt_str(items::LABEL).ok().flatten().is_some_and(|label| !label.is_empty()));
    }
    let _linked = ctx.nested_keys("residents").len(); // the keys about to be linked
    Ok(ctx)
}
```

`ctx.nested_rows(name)` reads the rows to create. `after_insert`, `after_update` and
`after_patch` run when every related row is written, inside the transaction, and read them with
`ctx.nested(name)`; on update, `ctx.removed(name)` gives the rows a mode removed:

```rust
async fn notify(ctx: AfterInsert) -> HookResult<AfterInsert> {
    let comments: &[Record] = ctx.nested("comments"); // as stored; empty when not sent
    if comments.len() > 10 {
        return Err(ApiError::bad_request("too_many", "Too many comments.").into()); // rolls everything back
    }
    Ok(ctx)
}
```

The response is the created row plus each relation the body sent, under its name, through the
`Nested` view: an object for has_one, a list for has_many and through. A relation the body did
not send has no key.

## Transactions

An insert, update or patch with `.nested(..)` always runs in one
[transaction](../03-business-logic/06-transactions.md), without `.transaction()`. A failed related
row, a refused policy, an error in any hook: the whole request is rolled back.

## OpenAPI and the JS client

The [OpenAPI document](../05-api-and-clients/01-openapi-and-docs-ui.md) has the relation keys in
the body (with the `.create([..])` fields or the `.input` type, their rules, `maxItems`, and on update the mode) and in the response, so
the [generated client types](../05-api-and-clients/05-js-client.md#nested-writes) have them:

```ts golden=client/example.ts#client_nested
```

## Startup checks

| Code | When |
|---|---|
| `KERVAN-E121` | the relation does not start at the endpoint's table; `Nested::has_one` with a has_many relation (or the like); the view is of another table; the relation's name is also a fillable column; a relation written twice; a mode the kind does not have (has_many only creates, through only links, has_one needs one of the two) |
| `KERVAN-E122` | has_many or through without `.max_items(n)`, or `n` outside 1 to 1000; `.max_items` on has_one |
| `KERVAN-E124` | the has_many foreign key or a fixed column of the relation in `.create([..])`; `.pivot_timestamps(..)` with a column that is not a timestamp of the pivot table (or is a link or fixed column), or on a relation without a pivot table |
| `KERVAN-E117` | `.pivot(..)` not on a through, or with another table; `.key` / `.position` on a wrong column (not the key, not an integer, in `.create`, a link or fixed column); `.position` on has_one; `.key`, `.position` or row hooks on a through without `.pivot(..)`, or on a has_one that only links; `.before_remove` on a through without `.pivot(..)` |
| `KERVAN-E118` | `insert().key(..)` on a key the client may send (fillable or with rules), or of a type it cannot fill (only uuid and text keys) |
| `KERVAN-E119` | on update or patch, a has_many or through without `.replace()`, `.append()` or `.sync()`; a mode on has_one |
| `KERVAN-E120` | `.sync()` on a through relation |
| `KERVAN-E109` | a related table whose policy has no `create` rule; a pivot table with a policy; on update, `.replace()` / `.sync()` without a `delete` rule, `.sync()` without an `update` rule |

`.create([..])` and `.validation(..)` also get the checks every form gets, against the related
table (`KERVAN-E010`, `KERVAN-E004`, `KERVAN-E011`).

## `--explain`

`kervan routes --explain` for the endpoint above, with a policy on `posts` and on `users`
(both `create(allow)`), as the test suite records it:

```
POST /api/posts  posts · insert → kervan::handlers::insert
  table        posts (pk: id, bigint)
  transaction  yes
  steps
     1  transaction.open
     2  form.fillable           title
     3  ▸ authorize allow       create rule → 403          (posts)
     4  ▸ authorize allow       create rule → 403          (users, for author)
     5  form.validate           column types
     6  nested.check            keys to link are rows the client may see → 400
     7  nested.author           INSERT INTO users · create or link · posts.user_id → users.id · create [name, email]
     8  action.insert           INSERT .. RETURNING *
     9  nested.comments         INSERT INTO comments · create · posts.id ← comments.post_id · create [body] · at most 2
    10  transaction.commit
```

`nested.check` is listed when a relation can link, and `nested.<name>` runs only for the
relations the body sent. An `.input` adds `nested.<name>.input` before the policies. A relation's
hooks follow its `nested.<name>` line (on update first `before_remove` and the delete policy,
then `before_each`, `before_write`, `after_write`). A per-row hook is listed once, though it runs
for every row.

## Not yet

- More than one level (`post → comments → attachments`).
- Running a nested write from a custom handler.

Until then, use the related table's own resource, a [link endpoint](01-resources-and-endpoints.md#links-over-a-pivot-table)
or an `.after_write` hook.
