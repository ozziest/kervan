# Nested writes

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

One `POST` can write the row **and** its related rows: a new author, the comments, the tag links.
Everything runs in one transaction (`.nested(..)` turns `.transaction()` on): any error leaves
nothing written. Nothing is guessed: only the relations named with `.nested(..)` are written,
only in the modes named, and a created row takes only the columns listed in `.create([..])`.

From `golden/src/tables/posts.rs` (`POST /posts` with `"tags": [1, 2]`):

```rust golden=src/tables/posts.rs#posts_nested
/// `POST /posts` with `"tags": [1, 2]`: one `post_tags` row per tag, written after the post, in
/// the same transaction. Only keys of existing tags; a tag that does not exist is a 400 on `tags`
/// and nothing is written. The response has the linked tags under `"tags"`.
fn tags_on_create() -> Nested {
    Nested::through(POST_TAGS, View::raw(&tags::TABLE))
        .link()
        .pivot_timestamps([post_tags::CREATED_AT]) // NOT NULL in post_tags
        .max_items(5) // the same limit as the link routes (`at_most_five`)
}
```

It is used as `posts.insert()...nested(tags_on_create())` in the same file. The three kinds
(the same setup runs in `crates/kervan/tests/integration/nested_writes.rs`):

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
| `Nested::has_many(rel, view)` | `.create([..])` + `.max_items(n)` | a list of objects, at most `n` | **after** the row; Kervan sets their foreign key |
| `Nested::through(rel, view)` | `.link()` + `.max_items(n)`, `.pivot_timestamps([..])` | a list of keys, at most `n`; duplicates count once | **after** the row: one pivot row per key |

Other methods on `Nested`: `.validation(Rules)` (replaces; every rule column must be in
`.create([..])`), `.timestamps(created, updated)` (a created row), `.pivot_timestamps([..])`
(through: pivot columns set to now on each link row, for a `NOT NULL created_at`).

**Rules (each enforced):**
- A created row takes only its `.create([..])` columns. Any other key is a field error
  `not_allowed` (`author.role`, `comments.1.post_id`), even without `.reject_unknown()`.
- The client never sets the parent link: a `has_many` foreign key in `.create([..])` is
  `KERVAN-E124`. Sending both `author` and `user_id` is a field error `prohibited` on `user_id`.
- A relation's fixed columns ("Relations" in [relations.md](relations.md), `.where_eq`) are set by Kervan on every created row, and
  `.pivot_where_eq` values on every pivot row. Listing one in `.create([..])` is `KERVAN-E124`;
  sending one is `not_allowed`. A key to link must match `.where_eq` (else `reference`).
- Validation of every row (the parent's and each related row's: rules + column types) runs first
  and the errors come back **together** in one `400 validation`, under the full path:
  `author.email`, `comments.3.body`. Shape errors: `object` (has_one item not an object),
  `array` (not a list), `max.items` (more than `n`).
- A key to link must be a row the client may see: the related table's row scope ("Row scopes" in [access.md](access.md)) and soft
  delete. Otherwise `reference` on `author.id` / `tags`. Linking never creates a row.
- Each created row runs **its own table's** `create` policy ("Policies" in [access.md](access.md)), on its own form. That holds
  even when the endpoint has `.skip_policy(..)` for its own table. A related table whose policy
  has no `create` rule is `KERVAN-E109`, and so is a through relation whose pivot table has a
  policy (nested links do not run policies yet).
- Hooks: only the endpoint's own hooks run (there are no table hooks). `before_insert` sees the
  parent form (a has_one foreign key is not set yet). `after_insert` runs after every related
  row is written: `ctx.nested("author")` → `&[Record]` (the created or linked row),
  `ctx.nested("comments")`, `ctx.nested("tags")` (the linked rows). An `Err` there rolls back
  everything.
- `reject_unknown()` does not refuse the relation names.
- Body is JSON only (a form or multipart body cannot nest).

**Response:** the row (201) plus each relation the body sent, under its name, shaped by the
`Nested` view (the view is required, like `Include::new`, so hidden columns stay visible in
review): has_one → an object, has_many / through → a list. A relation the body did not send has
no key. OpenAPI documents both the body keys and the response keys (`posts.nested_tags`), so
generated client types have them ([client-js.md](client-js.md)).

**`--explain`:** the created rows' policy steps, `form.validate`, `nested.check` (when a relation
links), `nested.<name>` for each has_one before `action.insert` and for each has_many / through after it.

**Build checks:** `KERVAN-E121` (relation not starting at the endpoint's table, a constructor
that does not match the relation's kind, a view of another table, a name that is also a fillable
column, a relation written twice, or a mode the kind does not have: has_many only creates, through
only links), `KERVAN-E122` (has_many / through without `.max_items(n)`, `n` outside 1 to 1000, or
`.max_items` on has_one), `KERVAN-E124` (the has_many foreign key or a fixed column of the
relation in `.create([..])`; `.pivot_timestamps(..)` with a column that is not a timestamp of the
pivot table, or is a link or fixed column, or on a relation without one). `.create([..])` and `.validation(..)` get the usual form checks against the related
table (`KERVAN-E010`, `E004`, `E011`).

**Not yet:** nested writes on `update` / `patch` (modes `replace`, `upsert`, `sync`), more than one
level (`post → comments → attachments`), and typed non-column inputs (`.input::<T>()`). Write
those with a link endpoint ("Many-to-many" in [relations.md](relations.md)), the related table's own resource, or hooks.
