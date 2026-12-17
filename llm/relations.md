# Relations and many-to-many

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

## Relations: `has_one`, `has_many`, `through`

Kervan supports all three kinds of relation. A relation is a plain `const` of type
`kervan::schema::Relation`, written by hand in the file of the table it **starts from**. The
argument order always goes from this table to the other one:

| Kind | Meaning | Written as | In a response |
|---|---|---|---|
| `has_one` | this row points at one row of the other table | `Relation::has_one(name, this_fk, other_key)` | an object or `null` |
| `has_many` | many rows of the other table point at this row | `Relation::has_many(name, this_key, other_fk)` | an array, `[]` when empty |
| `through` | many-to-many over a pivot table ("Many-to-many" in this file) | `Relation::through(name, this_key, pivot_to_this, pivot_to_other, other_key)` | an array, `[]` when empty |

`has_one`, in `golden/src/tables/posts.rs` (`posts.user_id → users.id`):

```rust golden=src/tables/posts.rs#author_relation
const AUTHOR: Relation = Relation::has_one("author", USER_ID, users::ID);
```

`has_many` is the other direction, a separate const in `golden/src/tables/users.rs`
(`users.id ← posts.user_id`):

```rust golden=src/tables/users.rs#user_posts_relation
/// `users.id ← posts.user_id`: `?with=posts`. has_many, so the include below says how many.
const POSTS: Relation = Relation::has_many("posts", ID, posts::USER_ID);
```

A relation does nothing by itself: it creates no route, runs no query and is not derived from the
database's foreign keys (`kervan relations suggest` prints drafts to copy). It works only where an
endpoint line names it:

| Use | has_one | has_many | through | Section |
|---|---|---|---|---|
| `?with=` include: `.include(..)` / `.include_spec(..)` | yes | yes, with `.limit(n)` or `.unlimited("why")` (`KERVAN-E054`) | yes, same limit rule, plus `.pivot([..])` | "Related rows" in [queries.md](queries.md) |
| `?q=` related filter: `.filter_related(relation, column, ops)` | yes (`LEFT JOIN`) | yes (`EXISTS`: at least one related row matches) | yes (`EXISTS`) | "Query language" in [queries.md](queries.md) |
| nested routes: `Parent::from_relation(relation, segment).param(..)` | yes | yes | yes (the `.through(..)` resource) | "Nested resources" in [resources.md](resources.md), "Many-to-many" in this file |
| link writes: `.through(relation)` with `attach` / `detach` / `sync` | no | no | yes | "Many-to-many" in this file |
| `.must_exist(relation)` on insert, update, patch | yes | no (`KERVAN-E023`) | no (`KERVAN-E023`) | "must_exist" in [forms.md](forms.md) |
| nested writes: `insert()` / `update()` / `patch().nested(Nested::..)`, `put_nested` | create and/or link | create (+ `.replace` / `.append` / `.sync` on update) | link (+ `.replace` / `.append`) | [nested-writes.md](nested-writes.md) |

A `has_many` include, from `golden/src/tables/users.rs` (`GET /users/{id}?with=posts` → the user
with `"posts": [..]`, newest 10):

```rust golden=src/tables/users.rs#user_posts_include
users
    .show()
    .middleware(middlewares::notice_admin)
    .middleware(kervan::auth::optional("auth"))
    .can([Action::Update]) // each answer has `_can.update`: may the caller edit this user?
    .include_spec(
        Include::new(POSTS, View::new(&posts::TABLE).hide([posts::BODY]))
            .order_by([desc(posts::CREATED_AT)])
            .limit(10),
    );
```

- `.include(relation, view)` (the shortcut) has no limit, so for `has_many` and `through` use
  `.include_spec(Include::new(..).limit(n))`.
- A `has_many` include brings at most `n` rows per parent and does not mark a cut list. For all
  of a user's posts, publish a nested resource ("Nested resources" in [resources.md](resources.md)): `GET /users/{user_id}/posts`, paginated.
- Writing child rows goes through the child table's own resource (top-level, or nested with
  `.under(..)` so the URL sets the foreign key), or through the parent's insert, update or patch
  with `.nested(Nested::has_many(..))` ([nested-writes.md](nested-writes.md)); on update / patch it names a mode
  (`.replace()`, `.append()`, `.sync()`).
- An include or `must_exist` names a relation that starts at the resource's table; another
  table's relation is `KERVAN-E020` (include) or `KERVAN-E010` (`must_exist`).

### Shared tables: fixed conditions (`.where_eq`, `.pivot_where_eq`)

A shared (polymorphic) table serves several tables: `notes(target_type, target_id, body)`, where
`target_type = 'posts'` means `target_id` is a post's id. A plain relation would mix the owners'
rows, so the relation states which rows are its own. From `golden/src/tables/notes.rs`:

```rust golden=src/tables/notes.rs#post_notes_relation
/// `posts.id ← notes.target_id`, only the rows with `target_type = 'posts'`. Every use of the
/// relation adds that condition, and every write through it sets the column, so the client
/// never sends `target_type`. Checked while compiling: `target_type` is a column of notes and
/// `'posts'` fits its `VARCHAR(20)`.
pub const POST_NOTES: Relation =
    Relation::has_many("notes", posts::ID, notes::TARGET_ID).where_eq(notes::TARGET_TYPE, "posts");
```

| Method (all `const`, chained after the constructor) | Column | Value types |
|---|---|---|
| `.where_eq(col, "text")`, `.where_eq_int(col, n)`, `.where_eq_bool(col, b)` | of the other table | `&'static str` for `Text`, `Varchar(n)` (at most `n` chars), `Enum` (one of its values); `i64` for `Integer` (32-bit range) / `BigInt`; `bool` for `Boolean` |
| `.pivot_where_eq(..)`, `.pivot_where_eq_int(..)`, `.pivot_where_eq_bool(..)` | of the pivot table (`through` only) | same |

Compile errors (const assertions): a column of another table, a link column, a value that does
not fit, the same column twice, more than 4 conditions, `pivot_where_eq` without a pivot.

What it does, everywhere the relation is used (nothing to repeat on endpoint lines):

| Use | Effect |
|---|---|
| include (`?with=notes`) | `AND notes.target_type = 'posts'` |
| related filter (`?q=`) | inside the `EXISTS`; for has_one in the `LEFT JOIN .. ON` (a row of another type is `null`) |
| nested route `Parent::from_relation(REL, ..)` | `query.base` filters on it, `form.bind_parent` sets it; for has_one the parent check requires it (404 otherwise). `Parent::new(..).link(..)` carries no condition |
| `.through(REL)` resource and attach / detach / sync | the pivot join holds `.pivot_where_eq`; attach and sync write it into each new pivot row; detach and sync delete only rows with it; an `attach` id must match `.where_eq` (`reference`) |
| nested writes ([nested-writes.md](nested-writes.md)) | created rows and pivot rows get the value; a linked key must match (`reference`) |
| `Scope::fixed(REL)` ("Row scopes" in [access.md](access.md)) | the conditions as a scope, for a `where_in_select` on the shared table |
| `REL.describe()`, `--explain` | `posts.id ← notes.target_id WHERE notes.target_type = 'posts'` |

The client never sends a fixed column: on a nested route it must not be fillable or have rules
(`KERVAN-E019`); in a nested write's `.create([..])` it is `KERVAN-E124`; a `before_link` hook
may not `ctx.set(..)` it (500). The nested route of golden:

```rust golden=src/tables/notes.rs#post_notes_routes
pub fn post_notes(api: &mut Api) {
    // /posts/{post_id}/notes: the relation is the parent, so the route also filters on
    // `target_type = 'posts'` and insert sets it (with `target_id` from the URL).
    let post_notes = api.resource("notes", &notes::TABLE);
    post_notes.under(Parent::from_relation(POST_NOTES, "posts").param("post_id"));
    post_notes.middleware(middlewares::notice_admin); // the post must be visible (`visible_posts`)
    post_notes.middleware(kervan::auth::optional("auth"));

    // GET /posts/{post_id}/notes
    post_notes.paginate(PAGINATE_DEFAULTS);

    // POST /posts/{post_id}/notes  {"body": ".."}  → target_type = 'posts', target_id = {post_id}
    post_notes
        .insert()
        .with(admin_only)
        .fillable([notes::BODY])
        .validation(Rules::new().field(notes::BODY, [required(), max(500)]));
}
```

A shared pivot as a many-to-many (`audiences(target_type, target_id, department_id)`):

```rust
pub const DEPARTMENTS: Relation =
    Relation::through("departments", activities::ID, audiences::TARGET_ID, audiences::DEPARTMENT_ID, departments::ID)
        .pivot_where_eq(audiences::TARGET_TYPE, "activities");
```

- `Relation::where_eq` is not `Include::where_eq` ("Related rows" in [queries.md](queries.md)): the include one narrows one include on
  one endpoint ("approved comments only"); the relation one decides which rows belong to the
  relation at all, for reads and writes.
- Designing new tables: one table per owner (`post_notes`, `tag_notes`) with a real foreign key
  is equally good, and the number of tables is not a concern. Use a shared table only when it
  exists already or its rows are handled the same for every owner, and then **always** with
  `.where_eq` on every relation that reads it; without it, the owners' rows mix.

## Many-to-many: `Relation::through` and links

Students and courses, posts and tags: rows of two tables linked by the rows of a third, the
**pivot table** (`post_tags`: one row per post–tag pair). The pivot table is a plain table in your
migrations; give it `UNIQUE (post_id, tag_id)` and an index on the second column:

```sql
CREATE TABLE post_tags (
    id BIGSERIAL PRIMARY KEY,
    post_id BIGINT NOT NULL REFERENCES posts (id),
    tag_id BIGINT NOT NULL REFERENCES tags (id),
    created_at TIMESTAMPTZ NOT NULL,
    UNIQUE (post_id, tag_id)
);
CREATE INDEX post_tags_tag_id ON post_tags (tag_id);
```

The relation names all four columns. Nothing is guessed from names or foreign keys:

```rust golden=src/tables/post_tags.rs#post_tags_relation
/// `posts.id ← post_tags.post_id · post_tags.tag_id → tags.id`: the tags of a post, over the
/// `post_tags` table. Argument order: (name, key of posts, pivot column that holds it, pivot
/// column of the other table, key of tags). Nothing is guessed from the names.
pub const POST_TAGS: Relation = Relation::through("tags", posts::ID, post_tags::POST_ID, post_tags::TAG_ID, tags::ID);
```

- Checked while compiling: both pivot columns are of one table (a third one), and each key fits
  the pivot column that holds it (both integers, both text, or the same type).
- Reading: `?with=tags` ("Related rows" in [queries.md](queries.md), with `.pivot([..])` for the link's own columns) and
  `?q={"tags.name":"rust"}` ("Query language" in [queries.md](queries.md), `EXISTS`).
- Writing the links from one side: a resource of the other table, under the parent, with
  `.through(relation)`:

```rust golden=src/tables/post_tags.rs#post_tags_routes
pub fn post_tags(api: &mut Api) {
    // /posts/{post_id}/tags: the tags linked to one post. The parent's link is the pivot column
    // that holds the post's id; the post must exist and be visible (`visible_posts`).
    let links = api.resource("tags", &tags::TABLE);
    links
        .under(
            Parent::new("posts", posts::ID)
                .param("post_id")
                .link(post_tags::POST_ID),
        )
        .through(POST_TAGS);
    links.middleware(middlewares::notice_admin); // drafts are visible to admins and their author
    links.middleware(kervan::auth::optional("auth"));

    // GET /posts/{post_id}/tags
    links
        .paginate(PAGINATE_DEFAULTS)
        .default_sort([asc(tags::NAME)]);

    // POST   /posts/{post_id}/tags      {"ids": [1, 2]}  → {"attached": [..]}
    // DELETE /posts/{post_id}/tags/{id}                 → 204
    // PUT    /posts/{post_id}/tags      {"ids": [2, 3]}  → {"attached": [..], "detached": [..]}
    links
        .attach()
        .with(admin_only)
        .max_ids(10)
        .before_link(at_most_five)
        .before_link(stamp);
    links.detach().with(admin_only);
    links
        .sync()
        .with(admin_only)
        .max_ids(10)
        .before_link(at_most_five)
        .before_link(stamp);
}
```

- The last parent is the relation's first column (`posts.id`), linked by the pivot column that
  holds it (`post_tags.post_id`). `Parent::from_relation(POST_TAGS, "posts").param("post_id")`
  writes the same.
- Reads (`paginate`, `cursor_paginate`, `list_all`, `show`) join the pivot table:
  `FROM tags JOIN post_tags ON post_tags.tag_id = tags.id WHERE post_tags.post_id = {post_id}`.
  `show` is a 404 for a tag that is not linked.
- `attach` (`POST`, `{"ids": [..]}`): links the rows; rows already linked are skipped, not an
  error. Answers `200 {"attached": [the new ones]}`.
- `detach` (`DELETE /{id}`): removes the pivot row; the tag stays. Not linked: 404. Answers 204.
- `sync` (`PUT`, `{"ids": [..]}`): the links become exactly these rows. Answers
  `200 {"attached": [..], "detached": [..]}`. Links to rows the client may not see (soft-deleted,
  outside the row scope) are not counted and not touched.
- Every id must be a row of the resource table the client may see, or the request is
  `400 validation` with `reference` on `ids`; nothing is written. A body that is not
  `{"ids": [..]}` of key values is `400 link.ids`; more than `.max_ids(n)` (default 100) is
  `400 link.too_many`.
- Always one transaction. The parent check and the row scopes are the same as on any nested
  resource.
- A `.through(..)` resource writes links, not rows: insert, upsert, update, patch, delete,
  force_delete and search on it are `KERVAN-E091`. Publish the table itself as its own resource.
- Cache: the links live in the pivot table. Cached reads that use it (a `?with=tags` include, a
  `tags.*` filter, a through resource) are tagged with it, and `.invalidate_cache()` on a link
  endpoint clears exactly those (`KERVAN-E043` asks when one exists).
- Hooks: `before_link` sees `linked` (the rows linked now) and the change (`attach`, `detach`);
  it may refuse, change the lists, or set the new pivot rows' other columns. Kervan checks
  `attach` again after it, so a hook cannot link a row that does not exist. `after_link` sees
  `attached` and `detached`, inside the transaction.

```rust golden=src/tables/post_tags.rs#post_tags_hooks
/// A post has at most five tags. `linked` is what the post has now; `attach` and `detach` are
/// what this request changes.
async fn at_most_five(ctx: BeforeLink) -> HookResult<BeforeLink> {
    if ctx.linked.len() + ctx.attach.len() - ctx.detach.len() > 5 {
        return Err(ApiError::bad_request("post_tags.too_many", "A post has at most 5 tags.").into());
    }
    Ok(ctx)
}

/// `post_tags.created_at` is NOT NULL: every new link gets the current time.
async fn stamp(mut ctx: BeforeLink) -> HookResult<BeforeLink> {
    ctx.set(post_tags::CREATED_AT, format_timestamp(&now()));
    Ok(ctx)
}
```

- The pivot table can still be published as an ordinary resource when its rows have more to
  say (a grade per enrollment, edited by itself). Both ways work side by side.
- A shared pivot (`audiences(target_type, target_id, department_id)`):
  `.pivot_where_eq(audiences::TARGET_TYPE, "activities")` on the relation. Reads join with it,
  attach and sync write it, detach and sync delete only those rows ("Relations" in this file, "Shared tables").
