# Nested writes

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

One `POST`, `PUT` or `PATCH` can write the row **and** its related rows: a new author, the
comments, the tag links. Everything runs in one transaction (`.nested(..)` turns `.transaction()`
on): any error leaves nothing written. Nothing is guessed: only the relations named with
`.nested(..)` are written, only in the modes named, and a created row takes only the columns
listed in `.create([..])` (or the rows an `.input(hook)` gives).

Every step has an escape hatch: server values (`.key`, `.position`, `before_each`), the app's own
body shape (`.input`), hooks on all rows (`before_write`, `after_write`, `before_remove`), and the
parent's own hooks see and may change the nested rows. Use them before writing a route by hand.

## The type alias

`Nested` is generic over the app state, so its hooks get `ctx.state`. Declare aliases once (from
`golden/src/app.rs`):

```rust golden=src/app.rs#nested_aliases
/// `.nested(..)`: the relation, and the contexts of its hooks (`.input`, `.before_each`,
/// `.before_write`, `.after_write`, `.before_remove`).
pub type Nested = kervan::Nested<AppState>;
pub type NestedInput<T> = kervan::NestedInput<AppState, T>;
pub type NestedRow = kervan::NestedRow<AppState>;
pub type NestedRows = kervan::NestedRows<AppState>;
```

## Kinds and modes

From `golden/src/tables/posts.rs` (`"tags": [1, 2]` on `POST /posts` and `PATCH /posts/{id}`):

```rust golden=src/tables/posts.rs#posts_nested
/// `"tags": [1, 2]` on `POST /posts` and `PATCH /posts/{id}`: one `post_tags` row per tag,
/// written after the post, in the same transaction. Only keys of existing tags; a tag that does
/// not exist is a 400 on `tags` and nothing is written. On patch the sent list replaces the
/// post's tags (not sent: they stay). The response has the linked tags under `"tags"`.
fn tags_nested() -> Nested {
    Nested::through(POST_TAGS, View::raw(&tags::TABLE))
        .link()
        .pivot_timestamps([post_tags::CREATED_AT]) // NOT NULL in post_tags
        .replace() // on patch: the sent tags become the post's tags
        .max_items(5) // the same limit as the link routes (`at_most_five`)
}
```

The three kinds (the same setup runs in `crates/kervan/tests/integration/nested_writes.rs`):

```rust
posts.insert()
    .fillable([posts::TITLE])
    .nested(
        Nested::has_one(POST_AUTHOR, views::public_user())  // posts.user_id → users.id
            .create([users::NAME, users::EMAIL])             // {"author": {"name": .., "email": ..}}
            .or_link()                                       // or {"author": {"id": 5}}
            .validation(Rules::new().field(users::EMAIL, [required(), email()])),
    )
    .nested(
        Nested::has_many(POST_COMMENTS, View::raw(&comments::TABLE))  // posts.id ← comments.post_id
            .create([comments::BODY])                                 // {"comments": [{"body": ..}, ..]}
            .max_items(20),
    )
    .nested(Nested::through(POST_TAGS, View::raw(&tags::TABLE)).link().max_items(5)); // {"tags": [1, 2]}
```

| Constructor | Modes | Body key (the relation's name) | Written |
|---|---|---|---|
| `Nested::has_one(rel, view)` | `.create([..])`, `.link()`, or both (`.create([..]).or_link()`) | an object; with link, `{"<key>": 5}` (exactly the related key) names an existing row | **before** the row; its key goes into the row's foreign key |
| `Nested::has_many(rel, view)` | `.create([..])` (or `.input`) + `.max_items(n)` | a list of objects, at most `n` | **after** the row; Kervan sets their foreign key |
| `Nested::through(rel, view)` | `.link()` + `.max_items(n)`, `.pivot_timestamps([..])` | a list of keys, at most `n`; duplicates count once | **after** the row: one pivot row per key |

Other methods: `.validation(Rules)` (replaces; every rule column must be in `.create([..])`),
`.timestamps(created, updated)` (a created row), `.pivot_timestamps([..])` (through: pivot columns
set to now on each link row, for a `NOT NULL created_at`), `.body_key("assignee_ids")` (the body
key when it is not the relation's name; the response key stays the name).

## Server values and row hooks

| Method | What it does |
|---|---|
| `.key(Key::uuid_v7())` | generates the primary key of each written row (through: of each pivot row). The key column may not be in `.create([..])`. For keys the database does not generate. |
| `.position(column)` | sets this integer column to the row's place in the body list: 0, 1, 2 … (`sort_order`). Not on has_one. |
| `.before_each(hook)` | `NestedRow`: awaited for each row just before it is written. `ctx.row` already has the client columns, parent link, fixed columns, timestamps, key and position. Set server values with a plain `ctx.row.set(col, value)`; stop with `Err(ctx.field_error(col, code, text))` (path `name.index.col`). |
| `.before_write(hook)` | `NestedRows`: awaited once with all the relation's rows, after every `before_each`. Change, reorder, add or remove rows. |
| `.after_write(hook)` | `NestedRows`: awaited once the rows are written, with the rows as stored. |
| `.before_remove(hook)` | `NestedRows`: on update / patch, before `.replace()` / `.sync()` removes stored rows, with the rows that will go. Clean up what points at them, refuse with `Err`, or take a row out of `ctx.rows` to keep it. |
| `.pivot(&TABLE)` | through only: pivot rows are written as records, so `.key`, `.position` and the hooks above apply to them (a pivot with its own `id`, `institution_id`, `sort_order`). Must be the relation's pivot table. |

`NestedRow` fields: `req`, `db`, `state`, `endpoint`, `action` (`Create` or `Update`), `name`,
`index`, `parent` (the parent row, with its key), `row`. `NestedRows` has `rows` instead of
`index` and `row`. All hooks append; an `Err` rolls back the whole request. The endpoint itself
can generate its key with `insert().key(Key::uuid_v7())` (not on a fillable or ruled key, and only
on a uuid / text key: `KERVAN-E118`).

## Your own body shape: `.input(hook)`

When the client sends something that is not a list of rows (plain texts, an object with ids and a
flag), `.input(hook)` reads it. Kervan turns the body value into `T` first (a `serde` type that
also derives `schemars::JsonSchema`, which documents it in OpenAPI); a value that does not fit is
a `400 validation` with code `input` on the body key. The hook gives the rows to create
(`ctx.create(rows)`) or the keys to link (`ctx.link(keys)`), and may set parent columns
(`ctx.parent.set(..)`). Every usual step (rules, types, policies, links visible, row hooks) still
runs on what it gives. From `golden/src/tables/posts.rs`:

```rust golden=src/tables/posts.rs#posts_nested_notes
/// `"notes": ["Check the dates", "Ask Ada"]` on `POST /posts` and `PATCH /posts/{id}`: plain
/// texts, not objects. Each becomes a `notes` row of the post; the relation sets
/// `target_type = 'posts'` and `target_id`. On patch the list replaces the post's notes.
fn notes_nested() -> Nested {
    Nested::has_many(POST_NOTES, View::new(&notes::TABLE).hide([notes::TARGET_TYPE]))
        .input(notes_from_texts) // the body shape is ours: a list of strings
        .validation(Rules::new().field(notes::BODY, [required(), max(500)]))
        .before_each(tidy_note)
        .replace()
        .max_items(10)
}

/// The body value arrives as `Vec<String>` (anything else is a 400 on `notes`); each text is one
/// row to create. The rows then get the rules above and the notes policy, like a client's.
async fn notes_from_texts(mut ctx: NestedInput<Vec<String>>) -> HookResult<NestedInput<Vec<String>>> {
    let rows = ctx
        .body
        .iter()
        .map(|text| Record::new().with(notes::BODY, text.as_str()))
        .collect();
    ctx.create(rows);
    Ok(ctx)
}

/// Runs for each note just before it is written: `ctx.row` already has `target_type` and
/// `target_id`. A server-side value goes in here with a plain `set`.
async fn tidy_note(mut ctx: NestedRow) -> HookResult<NestedRow> {
    let body = ctx.row.require_str(notes::BODY)?.trim().to_string();
    ctx.row.set(notes::BODY, body);
    Ok(ctx)
}
```

## Update and patch

`.nested(..)` works on `update()` and `patch()` with the same definitions; the transaction is on.
A relation the body does not send is not touched. has_many and through must say what happens to
the rows already there (`KERVAN-E119` otherwise; a mode on has_one is `E119` too):

| Mode | has_many | through |
|---|---|---|
| `.replace()` | stored rows are removed (DELETE, or soft delete when the table has one), the sent rows created | old links removed, the sent ones written |
| `.append()` | sent rows are added, stored ones stay | sent links added (ones already there are skipped) |
| `.sync()` | a sent row with its key (`{"id": .., "label": ..}`) updates that row (it must belong to this parent, else `reference` on `name.i.id`); one without a key is created; a stored row left out is removed. Rows keep their keys. | not allowed (`KERVAN-E120`) |

has_one on update creates or links a row and sets the parent's foreign key, as on insert. Modes
are ignored on insert. Removing runs `before_remove`, then the related table's `delete` policy on
each removed has_many row; `.sync()` runs its `update` policy on each updated row. A related table
with a policy needs those rules (`KERVAN-E109`).

```rust golden=src/tables/posts.rs#posts_patch_nested
posts
    .patch()
    .with(write)
    .fillable(FIELDS)
    .validation(validation())
    .touch(UPDATED_AT)
    .nested(tags_nested()) // the same definitions as on insert; `.replace()` applies here
    .nested(notes_nested())
    .sync_search(&POSTS_INDEX);
```

`resource.put_nested(nested)` adds `PUT /{path}/{id}/<body key>` that writes only that relation
(`PUT /tasks/{id}/residents {"residents": [1, 2]}`): the update flow with no fillable columns
(scope, soft delete, If-Match, policies, hooks). It returns the `Update` endpoint for hooks and
middleware.

## Rules (each enforced)

- A created row takes only its `.create([..])` columns. Any other key is a field error
  `not_allowed` (`author.role`, `comments.1.post_id`), even without `.reject_unknown()`. On
  `.sync()` the key is allowed too.
- The client never sets the parent link: a `has_many` foreign key in `.create([..])` is
  `KERVAN-E124`. Sending both `author` and `user_id` is a field error `prohibited` on `user_id`.
- A relation's fixed columns ("Relations" in [relations.md](relations.md), `.where_eq`) are set by Kervan on every created row, and
  `.pivot_where_eq` values on every pivot row. Listing one in `.create([..])` is `KERVAN-E124`;
  sending one is `not_allowed`. A key to link must match `.where_eq` (else `reference`).
- Validation of every row (the parent's and each related row's: rules + column types) runs first
  and the errors come back **together** in one `400 validation`, under the full path:
  `author.email`, `comments.3.body`. Shape errors: `object` (has_one item not an object),
  `array` (not a list), `max.items` (more than `n`), `input` (does not fit the `.input` type).
- A key to link must be a row the client may see: the related table's row scope ("Row scopes" in [access.md](access.md)) and soft
  delete. Otherwise `reference` on `author.id` / `tags`. Linking never creates a row.
- Each created row runs **its own table's** `create` policy ("Policies" in [access.md](access.md)), on its own form. That holds
  even when the endpoint has `.skip_policy(..)` for its own table. A related table whose policy
  has no `create` rule is `KERVAN-E109`, and so is a through relation whose pivot table has a
  policy (nested links do not run policies yet).
- `reject_unknown()` does not refuse the relation names (or `.body_key` names).
- Body is JSON only (a form or multipart body cannot nest).

## The parent's hooks

- `before_insert` / `before_update` / `before_patch` see the parent form (a has_one foreign key is
  not set yet) **and the nested input**: `ctx.nested_rows("comments")` → `&[Record]`,
  `ctx.nested_rows_mut("comments")` → `Option<&mut Vec<Record>>` to change them, `ctx.nested_keys("tags")` → the keys to link.
  The changed rows still get the row hooks.
- `after_insert` / `after_update` / `after_patch` run after every related row is written:
  `ctx.nested("author")` → `&[Record]` (the created or linked rows). On update,
  `ctx.removed("notes")` → the rows `.replace()` / `.sync()` removed. An `Err` there rolls back
  everything.

## Response, OpenAPI, explain

**Response:** the row (201 / 200) plus each relation the body sent, under its name, shaped by the
`Nested` view (the view is required, like `Include::new`, so hidden columns stay visible in
review): has_one → an object, has_many / through → a list. A relation the body did not send has
no key. OpenAPI documents the body keys (the `.input` type's schema with `maxItems`, the mode on
update, the key on `.sync()`) and the response keys, so generated client types have them
([client-js.md](client-js.md)).

**`--explain`:** `nested.<name>.input` for each `.input`, the created rows' policy steps,
`form.validate`, `nested.check` (when a relation links), `nested.<name>` for each has_one before
`action.insert` / `action.update` and for each has_many / through after it. After `nested.<name>`
come its hooks (`before_remove` and the delete policy when rows are removed, `before_each`,
`before_write`, the update policy on `.sync()`, `after_write`). A per-row hook or policy is listed
once, though it runs for each row.

## Build checks

- `KERVAN-E121`: relation not starting at the endpoint's table, a constructor that does not match
  the relation's kind, a view of another table, a name that is also a fillable column, a relation
  written twice, or a mode the kind does not have (has_many only creates, through only links).
- `KERVAN-E122`: has_many / through without `.max_items(n)`, `n` outside 1 to 1000, or `.max_items`
  on has_one.
- `KERVAN-E124`: the has_many foreign key or a fixed column in `.create([..])`;
  `.pivot_timestamps(..)` with a column that is not a timestamp of the pivot table, or is a link or
  fixed column, or on a relation without one.
- `KERVAN-E117`: `.pivot(..)` on a non-through or with another table; `.key` / `.position` on a
  wrong column (not the primary key, not an integer, in `.create`, a link or fixed column),
  `.position` on has_one; row hooks, `.key` or `.position` on a through without `.pivot(..)`, or on
  a has_one that only links; `before_remove` on a through without `.pivot(..)`. A `.body_key`
  that is a fillable column or another relation's key is `KERVAN-E121`.
- `KERVAN-E118`: `insert().key(..)` on a fillable or ruled key, or a key type it cannot fill.
- `KERVAN-E119` / `KERVAN-E120`: update modes (above).
- `.create([..])` and `.validation(..)` get the usual form checks against the related table
  (`KERVAN-E010`, `E004`, `E011`).

**Not yet:** more than one level (`post → comments → attachments`), and running a nested write
from a custom handler. Write those with the related table's own resource, a link endpoint
("Many-to-many" in [relations.md](relations.md)), or hooks (`after_write`).
