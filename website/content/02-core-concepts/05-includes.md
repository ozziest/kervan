+++
title = "Includes"
description = "Related rows in the response with ?with=: every Include method one by one, the client syntax, what comes back, and every error."
+++

A client can ask for related rows together with the main ones: `GET /api/posts?with=author`
returns each post with its author. You decide which relations an endpoint opens, in which shape
their rows come, and how many of them. Nothing is opened unless you write it.

This page first shows how includes are declared and asked for, then describes every `Include`
method one by one, with requests and the answers they get, then lists every error.

Every example on this page is also a test (`crates/kervan/tests/integration/include_reference.rs`)
that runs on SQLite, PostgreSQL and MySQL, so the answers shown are what Kervan does.

## Relations

A relation is a `const` in the table file it starts from. Kervan never derives one from a foreign
key. The arguments are the relation's name, a column of this table and a column of the other table:

```rust
// src/tables/posts.rs: posts.user_id → users.id
const AUTHOR: Relation = Relation::has_one("author", USER_ID, users::ID);
```

```rust golden=src/tables/users.rs#user_posts_relation
```

| Kind | Made with | Each parent gets |
|---|---|---|
| has_one | `Relation::has_one(name, local_column, other_column)` | one row as an object, or `null` |
| has_many | `Relation::has_many(name, local_column, other_column)` | a list of rows, possibly empty |
| through | `Relation::through(name, local, pivot_local, pivot_other, other)` | a list, read over a pivot table |

The relation's name is the name the client writes in `?with=` and the key the rows come under.

## The example tables

The examples on this page use five tables: `roles`, `authors`, `articles`, `comments` and
`tags`, plus the pivot table `article_tags`.

```rust
const AUTHOR: Relation = Relation::has_one("author", articles::AUTHOR_ID, authors::ID);
const ROLE: Relation = Relation::has_one("role", authors::ROLE_ID, roles::ID);
const COMMENTS: Relation = Relation::has_many("comments", articles::ID, comments::ARTICLE_ID);
const ALL_COMMENTS: Relation = Relation::has_many("all_comments", articles::ID, comments::ARTICLE_ID);
const TAGS: Relation =
    Relation::through("tags", articles::ID, article_tags::ARTICLE_ID, article_tags::TAG_ID, tags::ID);
const ARTICLES: Relation = Relation::has_many("articles", authors::ID, articles::AUTHOR_ID);
```

| Table | Rows |
|---|---|
| roles | 1 admin, 2 editor |
| authors | 1 Ada (`ada@x.io`, role 1), 2 Grace (role 2), 3 Linus (no role) |
| articles | 1 Rust (Ada), 2 SQL (Ada), 3 Draft (Ada, soft-deleted), 4 Anonymous (no author) |
| comments | on Rust: 1 first, 2 spam (not approved), 3 second, 4 third; on SQL: 5 only |
| tags | 1 rust, 2 db, 3 web |
| article_tags | Rust: web (position 1), rust (position 2); SQL: db (position 1) |

`GET /api/articles/{id}` opens four includes; `articles` has soft delete:

```rust
let articles = api.resource("articles", &articles::TABLE);
articles.soft_delete(articles::DELETED_AT);
articles
    .show()
    .fields([articles::ID, articles::TITLE, articles::AUTHOR_ID])
    .include_spec(
        Include::new(AUTHOR, View::new(&authors::TABLE).hide([authors::EMAIL]))
            .fields([authors::ID, authors::NAME, authors::ROLE_ID])
            .include(Include::new(ROLE, View::raw(&roles::TABLE))),
    )
    .include_spec(
        Include::new(COMMENTS, View::raw(&comments::TABLE))
            .where_eq(comments::APPROVED, true)
            .order_by([desc(comments::ID)])
            .limit(2),
    )
    .include_spec(
        Include::new(ALL_COMMENTS, View::raw(&comments::TABLE))
            .fields([comments::ID, comments::BODY])
            .before_query(approved_only)
            .unlimited("an article has a few comments"),
    )
    .include_spec(
        Include::new(TAGS, View::raw(&tags::TABLE))
            .order_by([asc(tags::NAME)])
            .pivot([article_tags::POSITION])
            .unlimited("an article has a few tags"),
    );
articles
    .paginate(PerPage { default: 10, min: 1, max: 10 })
    .default_sort([asc(articles::ID)])
    .include(AUTHOR, View::new(&authors::TABLE).hide([authors::EMAIL]));

let authors = api.resource("authors", &authors::TABLE);
authors.show().include_spec(Include::new(ARTICLES, View::raw(&articles::TABLE)).limit(10));
authors.list_all();   // no includes
```

Without `?with=`, `GET /api/articles/1` answers the row alone:

```json
{"id":1,"author_id":1,"title":"Rust","deleted_at":null}
```

## How to read the entries

- **Request** is the path and query a client sends. Most tables show only the part of the
  answer that the include adds, for example the value of `"author"`.
- **Answer** is that part, as JSON. Errors are always status `400` and show the `code`, the
  English `message` and the `params`.

## Rules every include follows

- **Closed until opened.** A relation the endpoint does not include is
  `400 include.unknown`. An endpoint with no include refuses `?with=` itself
  (`400 query.not_enabled`).
- **The view is required.** Every include names the view its rows go through, so a review
  always sees the shape of the related rows and which of their columns stay hidden.
  `View::raw(&TABLE)` says "as stored" on purpose. The app's maps (`api.map_records`) apply
  too.
- **No N+1.** Kervan sends one query per requested relation and level, with
  `WHERE key IN (..)` over the keys of all parents, never one query per row.
- **Empty is not an error.** A has_one whose key is `NULL` or whose row is missing comes as
  `null`. A has_many or through with no rows comes as `[]`.
- **Includes come after `?fields=`.** The parents' own columns are picked after the related rows
  are loaded, so `?fields=title&with=author` still finds the author through `author_id`, even
  though `author_id` is not in the answer.
- **Deleted and hidden rows stay out.** Soft-deleted related rows and rows outside the related
  table's [row scope](../03-business-logic/09-row-scopes.md) never come.
- **Lists are bounded.** A has_many or through include must say how many rows one parent may
  get (`.limit(n)` or `.unlimited("why")`), or the app does not start.

## Opening an include

```rust
posts.show().include(AUTHOR, public_user());                     // the short form
posts.show().include_spec(Include::new(AUTHOR, public_user()));  // the same, as an Include
```

`.include(relation, view)` is the short form for a has_one relation with nothing else. Every
other case uses `.include_spec(Include::new(relation, view) ..)`. A has_many or through relation
always does, because it needs a limit. An endpoint can have many includes, but each relation
only once per level (`KERVAN-E020`).

Includes work on `show`, `paginate`, `cursor_paginate`, `list_all` and `search`. On a list,
every row gets its related rows:

| Request | Answer (title and author of each row) |
|---|---|
| `GET /api/articles?with=author` | `[{"title":"Rust","author":{"id":1,"name":"Ada","role_id":1}},{"title":"SQL","author":{"id":1,"name":"Ada","role_id":1}},{"title":"Anonymous","author":null}]` |

The soft-deleted Draft is not in the list. Anonymous has no author, so its `"author"` is
`null`.

## The client syntax: `?with=`

`with` is a list of relation names. After a name, `{..}` picks columns of the related rows and
names nested relations. The grammar:

- A name is letters, digits and `_`.
- `,` and `|` both separate items. They mean the same; `|` is handy inside a URL that already
  uses commas.
- `{` and `}` open and close the list of a relation. They can nest to any depth the endpoint
  declares.
- Spaces are ignored (`%20` in a URL).
- An empty `?with=` is ignored.
- Anything else, a dot for instance, is `400 include.syntax`.

| Request | Answer |
|---|---|
| `?with=author` | `"author":{"id":1,"name":"Ada","role_id":1}` |
| `?with=author{name}` | `"author":{"name":"Ada"}` |
| `?with=author{name,role}` | `"author":{"name":"Ada","role":{"id":1,"title":"admin"}}` |
| `?with=author{name\|role}` | `"author":{"name":"Ada","role":{"id":1,"title":"admin"}}` |
| `?with=author{name},%20tags` | both, see below |
| `?with=` | the row alone |
| `?with=author.role` | `include.syntax`: The `with` parameter is not valid. |
| `?with=author{` | `include.syntax`: The `with` parameter is not valid. |
| `?with=author}` | `include.syntax`: The `with` parameter is not valid. |

The fifth line answers:

```json
{"id":1,"author_id":1,"title":"Rust","deleted_at":null,"author":{"name":"Ada"},"tags":[{"id":1,"name":"rust","pivot":{"position":2}},{"id":3,"name":"web","pivot":{"position":1}}]}
```

The [JavaScript client](../05-api-and-clients/05-js-client.md) builds `with` for you from a
typed list.

## `Include::new(relation, view)`

```rust
Include::new(AUTHOR, View::new(&authors::TABLE).hide([authors::EMAIL]))
```

Opens a relation, with the view its rows go through. The view must be of the table the relation
points at (`KERVAN-E021`), and the relation must start at the endpoint's table, or at the
parent include's table for a nested one (`KERVAN-E020`).

| Request | Answer |
|---|---|
| `GET /api/articles/1?with=author` | `"author":{"id":1,"name":"Ada","role_id":1}` |
| `GET /api/articles/4?with=author` | `"author":null` |
| `GET /api/articles/1?with=editor` | `include.unknown`: `with` names a relation this endpoint does not include. |
| `GET /api/authors/all?with=articles` | `query.not_enabled`: The `with` parameter is not enabled on this endpoint. (`params`: `{"param":"with"}`) |

`email` is not in the first answer: the view hides it. A hidden column never comes, whatever
the client asks for.

## `.fields([..])`

```rust
Include::new(AUTHOR, author_view()).fields([authors::ID, authors::NAME, authors::ROLE_ID])
```

Lets the client pick columns of the related rows: `?with=author{name}`. Without `.fields`,
related rows always come whole (minus the view's hidden columns), and naming a column inside
`{..}` is an error. Calling `.fields` again adds columns.

| Request | Answer |
|---|---|
| `?with=author` | `"author":{"id":1,"name":"Ada","role_id":1}` (no pick: every allowed column) |
| `?with=author{name}` | `"author":{"name":"Ada"}` |
| `?with=author{name,name}` | `"author":{"name":"Ada"}` (a repeated column counts once) |
| `?with=author{role}` | `"author":{"id":1,"name":"Ada","role_id":1,"role":{"id":1,"title":"admin"}}` |
| `?with=author{email}` | `include.field_not_allowed`: The field `email` cannot be selected in `author`. |
| `?with=author{nope}` | `include.unknown`: `with` names something `author` does not have. |
| `?with=author{role{title}}` | `include.field_not_allowed`: The field `title` cannot be selected in `role`. |

- Naming only a nested relation (`author{role}`) picks no column, so the author comes whole.
- `{..}` picks the related row's own columns only. The related key is not added for you: ask for
  `author{id,name}` if the client needs the id.
- Values a view map adds are not columns, so they stay whatever the client picks.
- `include.field_not_allowed` has the params `field` and `relation`. `include.unknown` inside
  `{..}` has the param `relation`.

## `.include(child)`

```rust
Include::new(AUTHOR, author_view())
    .include(Include::new(ROLE, View::raw(&roles::TABLE)))   // ?with=author{role}
```

A nested include: a relation of the related table. The child starts at the parent include's
table, and has every method this page describes, including its own children. The client names
it inside the parent's `{..}`.

| Request | Answer |
|---|---|
| `?with=author{name,role}` | `"author":{"name":"Ada","role":{"id":1,"title":"admin"}}` |
| `?with=author{name{x}}` | `include.unknown`: `with` names something `author` does not have. |

A nested relation loads after its parent, again in one query for all parent rows. Linus has no
role, so his `"role"` would be `null`.

## `.where_eq(column, value)`

```rust
Include::new(COMMENTS, View::raw(&comments::TABLE)).where_eq(comments::APPROVED, true)
```

Only related rows where `column = value` come. The column must be one of the related table's
columns and the value must have its type; otherwise the app does not start (`KERVAN-E053`).
Several `.where_eq` calls all apply.

| Request | Answer |
|---|---|
| `GET /api/articles/1?with=comments` | `"comments":[{"id":4,"article_id":1,"body":"third","approved":true},{"id":3,"article_id":1,"body":"second","approved":true}]` |

Comment 2 ("spam") is not approved, so it never comes. For a has_one include, a related row
that does not match comes as `null`.

This narrows one include on one endpoint. A condition that decides which rows belong to the
relation at all, such as `target_type = 'posts'` on a shared table, goes on the relation:
`Relation::has_many(..).where_eq(..)`. Then every include of it (and every filter, nested route
and write) holds it without a line here. See [shared tables](13-shared-tables.md).

## `.order_by([..])`

```rust
Include::new(COMMENTS, View::raw(&comments::TABLE)).order_by([desc(comments::ID)])
```

The order of the rows of a has_many or through list. The related table's primary key is always
added last, so rows with equal values keep a fixed order. Without `.order_by`, the order is the
primary key, ascending. Each call replaces the order.

The `comments` answer above is newest first (`desc(comments::ID)`). The `tags` answer below is
sorted by name: rust before web, although web was linked first.

## `.limit(n)`, `.unlimited("why")`

```rust
Include::new(COMMENTS, ..).limit(2)                                  // the first 2 per parent
Include::new(TAGS, ..).unlimited("an article has a few tags")        // every row
```

A user may have a million posts. So a has_many or through include must say how many rows one
parent gets, or the app does not start (`KERVAN-E054`):

- `.limit(n)`, 1 to 1000, gives each parent its first `n` rows in `order_by` order. It is
  still one query for all parents: the database numbers each parent's rows and keeps the first
  `n`.
- `.unlimited("why")` sends every row. The reason stays in the code, so review sees that the
  list was left open on purpose.

| Request | Answer |
|---|---|
| `GET /api/articles/1?with=comments` | 2 comments (third, second), although 3 are approved |
| `GET /api/articles/4?with=comments` | `"comments":[]` |

The response does not mark a list that was cut. When the client needs every row, open a
paginated endpoint on the related resource. This is `GET /users/{id}?with=posts` in the golden
project, the user's newest 10 posts without their body:

```rust golden=src/tables/users.rs#user_posts_include
```

A has_one include takes neither; one there is `KERVAN-E054` too.

## `.pivot([..])`

```rust
Include::new(TAGS, View::raw(&tags::TABLE))
    .order_by([asc(tags::NAME)])
    .pivot([article_tags::POSITION])
    .unlimited("an article has a few tags")
```

For a through relation. The other table's rows come as a list, loaded in one query joined over
the pivot table; the pivot rows themselves are not shown. `.pivot([..])` adds columns of the
link to each row under `"pivot"`. They belong to the link, not to either row: the same tag can
have position 1 on one article and 2 on another.

| Request | Answer |
|---|---|
| `GET /api/articles/1?with=tags` | `"tags":[{"id":1,"name":"rust","pivot":{"position":2}},{"id":3,"name":"web","pivot":{"position":1}}]` |

`.pivot` on a relation that is not through, or with a column that is not in the pivot table,
is `KERVAN-E090`. The golden project's tags of a post:

```rust golden=src/tables/post_tags.rs#post_tags_include
```

## Soft-deleted related rows

Deleted rows never come when the related table's resource has `.soft_delete(..)`:

| Request | Answer |
|---|---|
| `GET /api/authors/1?with=articles` | `"articles":[{"id":1,"author_id":1,"title":"Rust","deleted_at":null},{"id":2,"author_id":1,"title":"SQL","deleted_at":null}]` |

Ada wrote Draft too, but it is soft-deleted. For a table that no resource publishes, write its
column on the include: `.soft_delete(<table>::DELETED_AT)`.

## `.before_query(hook)`

Who may see which rows of a table is the table's [row scope](../03-business-logic/09-row-scopes.md),
and it applies to includes by itself: in the golden project, `?with=posts` brings drafts only to
admins and to their author, because the posts scope says so.

For a condition that belongs to one include only, add a `before_query` hook to it. In the
example, a request with the header `x-approved-only: yes` sees only approved comments under
`all_comments`:

```rust
async fn approved_only(mut ctx: IncludeQuery) -> HookResult<IncludeQuery> {
    if ctx.req.header("x-approved-only") == Some("yes") {
        ctx.query.where_eq(comments::APPROVED, true)?;
    }
    Ok(ctx)
}
```

| Request | Answer |
|---|---|
| `GET /api/articles/1?with=all_comments` | first, spam, second, third (`"all_comments":[{"id":1,"article_id":1,"body":"first","approved":true},{"id":2,..,"approved":false},..]`) |
| the same, with `x-approved-only: yes` | first, second, third |

- The hook gets the request (`ctx.req`), the database (`ctx.db`), the relation name
  (`ctx.include`) and an empty query on the related table (`ctx.query`). There is no app state:
  read the session from the request, where your middleware put it.
- It runs once per request, and only when the client asked for this relation.
- Kervan adds its own conditions after the hook: the parents' keys, soft delete, `where_eq`,
  the order and the limit. A hook can only narrow the rows, never widen them. The related
  table's row scope is added after the hook too.
- It may not set an order, a limit or an offset (use `.order_by(..)` and `.limit(..)`), or
  replace the query with one on another table. Either is a `500`, because it is a mistake in the
  code, not in the request.
- If the hook returns an error, that error is the response.

On a cached endpoint, a hook that narrows by the session needs a
[cache scope](01-resources-and-endpoints.md#caching-read-endpoints) that names the session;
otherwise one caller's narrowed response could reach another.

## Loading

After the main query, Kervan sends one `WHERE key IN (..)` query per requested relation and
level (in chunks of 500 keys), never one per row. A `.limit(n)` keeps this. The related rows go
through their include's view, then nested includes load the same way. Rows come under the
relation's name. `after_query` hooks see them.

`cargo run -- kervan routes --explain "GET /api/posts"` lists every include of the endpoint with
its relation, fields, condition, limit, hooks and view.

## Errors

Every mistake in `?with=` is a `400`:

| Code | When | Example | Message | Params |
|---|---|---|---|---|
| `query.not_enabled` | the endpoint has no include | `/api/authors/all?with=articles` | The `with` parameter is not enabled on this endpoint. | `param` |
| `include.syntax` | `with` cannot be read | `?with=author{` | The `with` parameter is not valid. | |
| `include.unknown` | a relation the endpoint does not include | `?with=editor` | `with` names a relation this endpoint does not include. | |
| `include.unknown` | inside `{..}`: neither a nested include nor a column | `?with=author{nope}` | `with` names something `author` does not have. | `relation` |
| `include.field_not_allowed` | a column that `.fields` does not allow | `?with=author{email}` | The field `email` cannot be selected in `author`. | `field`, `relation` |
| `include.duplicate` | a relation named twice at one level | `?with=author,author` | `author` is requested twice in with. | `relation` |

An include that cannot work stops the app at startup:

| Code | When | Message |
|---|---|---|
| `KERVAN-E020` | the relation does not start at the endpoint's (or parent include's) table | include: relation `role` (authors.role_id → roles.id) does not start at articles. |
| `KERVAN-E020` | a relation included twice at one level | include: `author` is included twice at the same level. |
| `KERVAN-E021` | the view is of another table | include: the view is for roles, but `author` points at authors. |
| `KERVAN-E053` | a `.where_eq` column of another table, or a value of the wrong type | `.where_eq(authors.name, 5)` does not fit table `authors`: the column must belong to it and the value must have the column's type (Text). |
| `KERVAN-E054` | a list with no limit | include: `comments` is a list (has_many or through), and nothing says how many rows one parent may get. |
| `KERVAN-E054` | a limit outside 1 to 1000 | include: `comments` has .limit(5000); it must be 1 to 1000. |
| `KERVAN-E054` | both `.limit` and `.unlimited` | include: `comments` has both .limit and .unlimited. |
| `KERVAN-E054` | `.unlimited` with an empty reason | include: `comments` has .unlimited("") with no reason. |
| `KERVAN-E054` | a limit on a has_one | include: `author` is has_one (one row per parent), but has .limit or .unlimited. |
| `KERVAN-E090` | `.pivot` on a relation that is not through | include: `author` has .pivot(..), but it is not a through relation (it has no pivot table). |
| `KERVAN-E090` | a pivot column of another table | include: .pivot(..) of `tags` names comments.body, which is not a column of article_tags. |

Every error code of Kervan is on the [errors page](../05-api-and-clients/03-errors.md).
