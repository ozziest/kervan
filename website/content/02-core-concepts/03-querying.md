+++
title = "Querying"
description = "Pages, fields, sorting and filters on list endpoints: what a client may ask, and only what you opened."
+++

A list endpoint answers `GET /api/posts` with a page of rows. Clients can then ask for a page, a
few columns, an order and a filter, in the query string. Each of these is **closed until the
endpoint opens it**, column by column. A parameter the endpoint did not open is a `400`:

```text
400 The `sort` parameter is not enabled on this endpoint.
```

The golden project opens most of them on its post list:

```rust golden=src/tables/posts.rs#posts_list
```

## Pages

`paginate` always takes its page size rules (see
[page size rules](01-resources-and-endpoints.md)). The client picks a page and a size:

```text
GET /api/posts?page=2&per_page=20
```

```json
{
  "data": [ ... ],
  "pagination": { "total": 41, "lastPage": 3, "perPage": 20, "currentPage": 2, "from": 20, "to": 40, "hasNext": true }
}
```

- A `page` that is missing, below 1 or not a number becomes `1`.
- A missing `per_page` is the endpoint's default. A value outside the range is
  `400 page.per_page`: `per_page must be between 1 and 100.`
- `list_all` has no pages: it returns every row, as a plain array. Use it only for small tables.
- Counting the rows (`total`) costs a `COUNT(*)` on every request, which on a big table can read
  the whole table. `.without_total()` drops it: the answer has no `total` and no `lastPage`, and
  `hasNext` still says whether there is another page.

## Cursor pages

Page numbers have two problems on big or busy lists. Page 5000 makes the database read and throw
away 100 000 rows first. And when a row is inserted while someone scrolls, every row moves down
by one, so they see a row twice or miss one. `cursor_paginate` has neither: each page starts
right after (or before) a row, not at a row number.

```rust
api.cursor_secret(&kervan::env::required("KERVAN_CURSOR_SECRET")?);

let feed = api.resource("feed", &posts::TABLE);
feed.cursor_paginate(PAGINATE_DEFAULTS)
    .order([desc(posts::CREATED_AT)])              // required; the primary key is added last
    .sortable([posts::TITLE, posts::PUBLISHED_AT]); // optional: ?sort= may pick these instead
```

```text
GET /api/feed                    first page
GET /api/feed?after=<next>       the page after
GET /api/feed?before=<previous>  the page before
GET /api/feed?last=true          the last page
```

```json
{
  "data": [ ... ],
  "pagination": { "perPage": 10, "next": "eyJz...", "previous": null, "hasNext": true, "hasPrevious": false }
}
```

- `next` and `previous` are `null` when there is no page that way. Rows always come in the
  list's order, whichever way the client moves.
- A cursor is opaque: the client sends it back as it came. Kervan signs it with the cursor secret,
  so a client cannot write its own. A changed cursor, one signed with another secret, or one made
  for another `sort` is a `400` (`page.cursor`), and the client starts from the first page.
- The order always ends with the primary key, so rows with the same `created_at` still have a
  fixed place. Nullable columns work; their empty values come last, as everywhere in Kervan.
- There is no `total`. Filters, fields, related rows, soft delete and nested resources work as on
  `paginate`.
- Give the database an index on the order columns plus the key, here `(created_at, id)`.
  `kervan routes --explain` prints the index each cursor endpoint wants.

## Fields

```rust
.fields([ID, TITLE, USER_ID, CREATED_AT])   // ?fields=id,title
.fields_any()                               // any column of the table
```

`?fields=` shapes the response only. Kervan still reads whole rows, so hooks and view maps see
every column. A column the view hides stays hidden even when a client names it, and a value a map
adds stays in the response.

## Sorting

```rust
.sortable([CREATED_AT, TITLE])        // ?sort=title,-created_at
.default_sort([desc(CREATED_AT)])     // when the client sends no ?sort
```

A `-` before a name means descending. Several names sort by the first, then the next. A column
that is not sortable is a `400` that lists the allowed ones.

## Filters

`?q=` is a JSON filter. Each column says which operators it allows:

```rust
.filter(TITLE, Ops::TEXT)                          // =, <>, like, not like
.filter(USER_ID, [Op::Eq, Op::In])                 // an exact list
.filter_related(AUTHOR, users::NAME, [Op::Eq])     // ?q={"author.name":"Ada"}
```

A key is a column name, with an operator after a dot:

```text
?q={"title.$like":"Rust*"}
?q={"user_id.$in":[1,2,3]}
?q={"age.$gte":18,"age.$lt":65}
?q={"deleted_at":null}
```

| Suffix | Meaning |
|---|---|
| none | `=`; a `null` value means `IS NULL` |
| `.$not` | `<>`; with `null`, `IS NOT NULL` |
| `.$gt`, `.$gte`, `.$lt`, `.$lte` | comparisons |
| `.$like`, `.$notLike` | `*` is the only wildcard; `%` and `_` match themselves |
| `.$iLike`, `.$notILike` | case-insensitive (not on SQLite) |
| `.$in`, `.$notIn` | 1 to 100 values |
| `.$between`, `.$notBetween` | `[from, to]` |

The operator groups are `Ops::EQUALITY`, `COMPARE`, `RANGE`, `SET`, `NULLS`, `TEXT` and
`TEXT_CI`. An allowed list is exact: allow `Ops::NULLS` too if clients may send `null`.

Each operator, with the SQL it runs, examples with their results on every database, and its
errors, is described one by one on [Filter operators](04-filter-operators.md). Read it before
you open the negative operators (`$not`, `$notIn`, `$notBetween`, `$notLike`): they never find
rows whose column is `NULL`.

### AND and OR

The keys of one object join with AND. A `$or.` prefix joins a key with OR. An array makes groups:

```text
?q={"title.$like":"Rust*","$or.user_id":7}          title LIKE 'Rust%' OR user_id = 7
?q=[{"user_id":7},[{"$or.published":true},{"title.$like":"Rust*"}]]
```

The second line reads `user_id = 7 OR (published AND title LIKE 'Rust%')`: the first key
of a group says how it joins the group before it.

AND and OR may not be mixed at one level: `{"a":1,"$or.b":2,"c":3}` is a `400`, because its
meaning depends on precedence. Write the groups out.

The client's filter is always one parenthesized group, joined with AND to what the endpoint
already requires: the parent link, the soft delete filter, `.where_eq` and your hook's
conditions. A `$or` cannot widen them.

### Values

Values are converted to the column's type: `{"age":"18"}` on an integer column is a `400`. `$like`
follows the database: case-insensitive for ASCII on SQLite, case-sensitive on PostgreSQL, the
column's collation on MySQL. `$iLike` is always case-insensitive.

A filter has at most 6 levels and 40 conditions.

### Related columns

`filter_related` lets a client filter on a column of a related table
(`?q={"author.name":"Ada"}`). A `has_one` relation is a `LEFT JOIN`. A `has_many` or `through`
relation is an `EXISTS` subquery, so a row comes once however many related rows match
(`?q={"tags.name":"rust"}`: posts with a tag named rust).

- The conditions of one object on the same relation describe the same related row:
  `{"tags.name":"rust","tags.id.$gt":3}` needs one tag that matches both.
- A `$or.` key and a separate array group are separate `EXISTS`, so they may match different rows.
- Soft-deleted related rows and rows outside the related table's row scope never match.
- A list relation back to the same table cannot be filtered (`KERVAN-E022`).
- A relation's fixed condition ([shared tables](13-shared-tables.md)) is part of the `EXISTS`,
  or of the has_one join's `ON`: `?q={"notes.body":"x"}` sees only the post notes, and a has_one
  row of another type counts as missing (`{"cover.url":null}` matches it).

## Deleted rows

On a resource with [soft delete](07-soft-delete.md), `.with_trashed()` opens
`?trashed=true`: deleted rows are listed too.

## In hooks

A `before_query` hook sees what the client asked as `ctx.conditions` (`fields`, `sort`, `filter`,
`trashed()`) and can change it. Kervan applies it right after that hook. See
[hooks and events](../03-business-logic/01-hooks-and-events.md).

## Errors

Every mistake in a query is a `400` that says what to fix:

```text
The filter `name >` is not allowed. Allowed on name: =, <>, like, not like
Filtering on this field is not allowed on this endpoint.
Invalid filter value for age: The age must be an integer.
Sorting by `email` is not allowed. Allowed: name, age
The field `email` cannot be selected on this endpoint.
```

Every code is listed on [errors](../05-api-and-clients/03-errors.md).
