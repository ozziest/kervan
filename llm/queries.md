# Pages, filters and includes

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

## Pagination

`GET /api/users?page=2&per_page=20`

```json
{ "data": [ ... ], "pagination": { "total": 41, "lastPage": 3, "perPage": 20, "currentPage": 2, "from": 20, "to": 40, "hasNext": true } }
```

- `.without_total()`: no `COUNT(*)` (on a big table it can read every row, on every request).
  The answer has no `total` and no `lastPage`; `hasNext` still says whether another page exists
  (Kervan reads one row more than the page). Pages still use OFFSET: deep pages stay slow and rows
  inserted meanwhile shift the pages. For infinite scroll use `cursor_paginate` ("Cursor pages" in this file).

- `paginate(PerPage { default, min, max })` always names its page rules, usually a shared const
  (`PAGINATE_DEFAULTS`). `.per_page(n)` changes the default and `.max_per_page(n)` the maximum
  for one endpoint. A fixed size is `min == max == default`.
- `page` that is missing, < 1 or not a number becomes 1. A missing `per_page` is the default.
- A value outside the range returns
  `400 page.per_page` with `{"min": 1, "max": 100}`.
- A query parameter the endpoint did not open (`fields`, `sort`, `q`, `with`, `trashed`) returns
  `400 The `<name>` parameter is not enabled on this endpoint.`

## Query language (`fields`, `sort`, `q`, `trashed`)

Everything is closed until the endpoint opens it:

```rust
posts
    .paginate(PAGINATE_DEFAULTS)
    .fields([ID, TITLE, CREATED_AT])                         // ?fields=id,title   (.fields_any(): any column)
    .sortable([CREATED_AT, TITLE])                           // ?sort=title,-created_at
    .default_sort([desc(CREATED_AT)])                        // when no ?sort; asc(..) also exists
    .filter(TITLE, Ops::TEXT)                                // =, <>, like, not like
    .filter(USER_ID, [Op::Eq, Op::In])                       // one line per column
    .filter_related(AUTHOR, users::NAME, [Op::Eq])           // ?q={"author.name":"Ada"} (has_one: LEFT JOIN)
    .filter_related(POST_TAGS, tags::NAME, [Op::Eq, Op::In]) // ?q={"tags.name":"rust"} (has_many, through: EXISTS)
    .with_trashed();                                         // ?trashed=true (needs soft_delete)
```

- `fields` shapes the response only. Kervan still reads whole rows, so hooks and view maps see every
  column. Picked columns that a view hides stay hidden. Values a map adds stay.
- `q` is JSON:
  - An object's keys join with AND; a `$or.` prefix joins with OR.
  - An array makes groups; a group's first key prefix joins it to the group before.
  - **AND and OR may not be mixed at one level**: `{"a":1,"$or.b":2,"c":3}` is a 400. Write
    `[{"a":1},[{"$or.b":2},{"c":3}]]` for `a OR (b AND c)`.
  - The client's filter is one parenthesized group, ANDed with the parent link, the soft delete
    filter, `.where_eq` and hook conditions. `$or` cannot widen them.
- Operator suffixes:
  - `.$not`, `.$gt`, `.$gte`, `.$lt`, `.$lte`
  - `.$like`, `.$notLike`, `.$iLike`, `.$notILike`: `*` is the only wildcard. `%`, `_` and `\\`
    in the value match themselves (the query says `ESCAPE '\\'`).
  - `.$in`, `.$notIn` (1 to 100 values), `.$between`, `.$notBetween` (`[from, to]`)
  - A `null` value means `IS NULL`; with `.$not` it means `IS NOT NULL`.
- `Ops`: `EQUALITY`, `COMPARE`, `RANGE`, `SET`, `NULLS`, `TEXT`, `TEXT_CI` (not on SQLite). An
  allowed operator list is exact: allow `Ops::NULLS` too if clients may send `null`.
- Values are converted to the column type: `{"age":"18"}` on an integer column is a 400. `$like`
  follows the database's rule: case-insensitive for ASCII on SQLite, case-sensitive on
  PostgreSQL, the column's collation on MySQL (usually case-insensitive). `$iLike` is always
  case-insensitive (`ILIKE` on PostgreSQL, `LOWER(col) LIKE LOWER(?)` on MySQL).
- Limits: at most 6 levels and 40 conditions per filter (400 beyond).
- **Operator reference** (each line checked by `crates/kervan/tests/integration/filter_reference.rs`
  on every backend; the website's "Filter operators" page has the examples):

  | `Op` | `q` | SQL | Notes |
  |---|---|---|---|
  | `Eq` | `{"age":36}` | `age = ?` | text: exact on SQLite and PostgreSQL, the collation on MySQL (`{"name":"ada"}` finds "Ada" on MySQL only) |
  | `Null` | `{"age":null}` | `age IS NULL` | its own operator: `Op::Eq` alone refuses `null` (`filter.operator_not_allowed`) |
  | `NotEq` | `{"age.$not":36}` | `age <> ?` | |
  | `NotNull` | `{"age.$not":null}` | `age IS NOT NULL` | |
  | `Gt` `Gte` `Lt` `Lte` | `{"age.$gte":18,"age.$lt":40}` | `age >= ? AND age < ?` | numbers, dates, times, timestamps; not in `Ops::TEXT` |
  | `In` `NotIn` | `{"id.$in":[1,3]}` | `id IN (?, ?)` | array of 1 to 100 values; repeats count once; an unknown value is not an error; no `null` in the list |
  | `Between` `NotBetween` | `{"age.$between":[25,50]}` | `age BETWEEN ? AND ?` | exactly `[from, to]`, both ends included; `[50,25]` finds nothing (no error) |
  | `Like` `NotLike` | `{"name.$like":"50%*"}` | `name LIKE ? ESCAPE '\'` | `*` is the only wildcard; `%` `_` `\` match themselves; no `*` = whole text; text value only (`filter.like_text`); case: SQLite ASCII-insensitive, PostgreSQL sensitive, MySQL collation |
  | `ILike` `NotILike` | `{"name.$iLike":"ADA*"}` | PG `ILIKE`; MySQL `LOWER(col) LIKE LOWER(?)` | always case-insensitive; `KERVAN-E014` on SQLite |

- **`NULL` never matches a comparison.** `$not`, `$notIn`, `$notBetween`, `$notLike`, `=` and
  the ordering operators skip rows whose column is `NULL` (`{"age.$not":36}` does not find a
  row with no age). Include them with OR: `[{"age.$not":36},{"$or.age":null}]`.
- Timestamps in `q` are RFC 3339 with an offset (`2026-01-10T10:00:00+01:00` equals
  `2026-01-10T09:00:00Z`); `"2026-01-10"` on a timestamp column is `filter.value`
  (`type.timestamp`). Dates are `YYYY-MM-DD`.
- Build checks of the allowed lists: `KERVAN-E012` (a LIKE operator on a non-text column),
  `KERVAN-E014` (`TEXT_CI` on SQLite), `KERVAN-E015` (ordering operators on `NUMERIC` on SQLite).
- **Related filters.** `filter_related(relation, column, ops)` opens `"<relation name>.<column>"`:
  - has_one: the related table is `LEFT JOIN`ed under the relation's name.
  - has_many and through: `EXISTS (SELECT 1 FROM ..)`. A row matches when **at least one** of
    its related rows does, and it comes once, however many match (`total` is not doubled).
  - The conditions of **one group** (one JSON object) on the same has_many / through relation
    share one `EXISTS`, so they describe **the same related row**:
    `{"tags.name":"rust","tags.id.$gt":3}` is one tag that is both. With `$or.` that is the same as
    either one. Separate groups (`[{"tags.name":"rust"},{"tags.name":"sql"}]`) are separate rows:
    a post with both tags.
  - A deleted row (its table's resource has `.soft_delete(..)`) never matches, and the related
    table's row scope ("Row scopes" in [access.md](access.md)) applies inside the `EXISTS`.
  - A has_many / through relation back to the same table is `KERVAN-E022`. Index the pivot's
    columns (`post_tags (tag_id)`): every `EXISTS` reads them.
- Hooks see the parsed request as `ctx.conditions` (`fields`, `sort`, `filter`, `trashed()`)
  in `before_query` and can change it there. Kervan applies it right after that slot.
- Errors (400), each with a stable `code`:
  - `filter.operator_not_allowed`: `The filter `name >` is not allowed. Allowed on name: =, <>, like, not like`
  - `filter.not_allowed`, `filter.unknown`, `filter.value` (`Invalid filter value for age: ..`,
    params `field`, `type`), `filter.ambiguous`, `filter.too_deep`, `filter.too_many`,
    `filter.syntax`, `filter.shape`, `filter.empty_group`, `filter.field_name`,
    `filter.unknown_operator` (`{"age.$eq":1}`), `filter.null_operator` (`null` with an operator
    other than `=` / `$not`), `filter.in_values` (`field`, `max`), `filter.between_values`
    (`field`), `filter.like_text` (`field`), `filter.binary` (`field`)
  - `sort.not_allowed` (`Sorting by `email` is not allowed. Allowed: name, age`), `sort.unknown`,
    `fields.not_allowed`, `fields.unknown`, `query.not_enabled`
  - Names in a message are the table's own columns, matched first; a message never repeats the
    client's text. The full list is on the website's errors page.

## Related rows: `.include(..)` and `?with=`

The relations named here (`has_one`, `has_many`, `through`) are written as in "Relations" in [relations.md](relations.md).

```rust
posts.show().include(AUTHOR, public_user());                      // ?with=author   (a View is required)

// the full form, for picked fields, nested includes, conditions, a limit and hooks:
posts.show().include_spec(
    Include::new(AUTHOR, public_user())
        .fields([users::ID, users::NAME])                         // ?with=author{name}
        .include(Include::new(USER_ROLE, View::raw(&roles::TABLE))),   // ?with=author{name,role}
);
posts.paginate(PAGINATE_DEFAULTS).include_spec(
    Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
        .where_eq(comments::APPROVED, true)                       // only these related rows
        .order_by([desc(comments::ID)])                           // has_many order (pk last)
        .limit(20)                                                // has_many: required, or .unlimited("why")
        .before_query(visible_comments),                          // narrow by the session
);
```

- Client syntax: `?with=author`, `?with=author{name,role{title}}`, `?with=author,comments{id|body}`.
  Inside `{..}` a name is a nested include or a column allowed by `.fields(..)`. Names are
  letters, digits and `_`; `,` and `|` both separate; spaces are ignored; an empty `?with=` is
  ignored; anything else (`author.role`, an unclosed `{`) is `include.syntax`. Each line below is
  checked by `crates/kervan/tests/integration/include_reference.rs` on every backend (the
  website's "Includes" page has the full examples):
  - `author{name}` → `{"name":"Ada"}`: only the picked columns; the related key is not added.
    `author{name,name}` counts once.
  - `author{role}` → the whole author plus `role`: naming only a nested include picks no column.
  - Without `.fields(..)` on the include, any column inside `{..}` is `include.field_not_allowed`
    (also for a nested include: `author{role{title}}`). A view's hidden column never comes.
  - `?fields=title&with=author{name}` → `{"title":"Rust","author":{"name":"Ada"}}`: the parent's
    `?fields=` is applied after loading, so the link column need not be picked.
  - has_one with a `NULL` key or no row → `null`; has_many / through with no rows → `[]`.
  - An endpoint with no include answers `?with=` with `query.not_enabled` (`params.param`).
- Result: under the relation's name. has_one gives an object or `null`; has_many gives an array
  (possibly empty).
- Loading: one `WHERE key IN (..)` query per requested relation and level (no N+1), after the
  main query and before `after_query`. `after_query` hooks see the included rows.
- Each included row goes through its include's view (hidden columns, maps) and the app maps.
- Errors (400):
  - `include.syntax`: The `with` parameter is not valid.
  - `include.unknown`: `with` names a relation this endpoint does not include. Inside `{..}`:
    `with` names something `author` does not have. (`params.relation`)
  - `include.field_not_allowed`: The field `email` cannot be selected in `author`.
    (`field`, `relation`)
  - `include.duplicate`: `author` is requested twice in with. (`relation`; at any level)
- `before_query` on an include that sets an order, limit or offset, or replaces the query with
  one on another table, is a 500 (a code mistake). Keys are loaded in chunks of 500 per query.
- A relation that does not start at the parent table, or one included twice, is `KERVAN-E020`. A view
  of another table is `KERVAN-E021`.
- **through (many-to-many).** The other table's rows come as an array, read in one query joined
  over the pivot table; the pivot rows themselves are not shown. The has_many rules apply (limit,
  order, soft delete, row scope, hooks). `.pivot([..])` adds columns of the pivot row to each item
  under `"pivot"`; they belong to the link, not to either row:

```rust golden=src/tables/post_tags.rs#post_tags_include
pub fn tags_of_post() -> Include {
    Include::new(POST_TAGS, View::raw(&tags::TABLE))
        .order_by([asc(tags::NAME)])
        .pivot([post_tags::CREATED_AT])
        .limit(20)
}
```

  `?with=tags` → `"tags": [{"id": 2, "name": "rust", "pivot": {"created_at": "2026-.."}}]`.
  `.pivot(..)` on a relation that is not `through`, or with a column of another table, is
  `KERVAN-E090`.
- Deleted related rows never come when the related table's resource has `.soft_delete(..)`. For a
  table published by no resource, say it on the include: `Include::new(..).soft_delete(column)`.
- **has_many (and through) needs a limit.** Write `.limit(n)` (1 to 1000) or `.unlimited("why the list stays
  small")`; neither, both, an out-of-range `n`, an empty reason, or either one on a has_one include
  is `KERVAN-E054`. `.limit(n)` gives each parent its first `n` rows in `order_by` order (primary key
  ascending by default), still in one query per relation (`ROW_NUMBER() OVER (PARTITION BY ..)`).
  The response does not mark a cut list; open a paginated endpoint on the related resource for
  the rest. The shortcut `.include(relation, view)` has no limit, so use `.include_spec(..)` for
  has_many.
- The related table's row scope ("Row scopes" in [access.md](access.md)) applies: `?with=posts` brings only the posts the caller
  may see. It runs once per requested relation, after the include's `before_query`.
- `.where_eq(column, value)` (append): only related rows with `column = value`. A has_one row that
  does not match comes as `null`. A column of another table or a value of the wrong type is
  `KERVAN-E053`.
- `.before_query(hook)` (append): `async fn(IncludeQuery) -> HookResult<IncludeQuery>`, with
  `req`, `db`, `include` (the relation name) and `query` (empty, on the related table). It runs once
  per request, only when the client asked for this relation. Kervan adds the parents' keys, soft
  delete, `where_eq`, order and limit **after** the hook, so a hook can only narrow the rows. A
  hook that sets an order, limit or offset is a 500 (use `.order_by` / `.limit`). Its `Err` is the
  response. There is no app state in the context: read the session from the request, put there by
  your auth middleware:

```rust
#[derive(Clone)]
struct CurrentUser { id: i64, tenant_id: i64 }

async fn auth(mut ctx: RequestCtx<AppState>) -> HookResult<RequestCtx<AppState>> {
    let user = find_session(&ctx.state, ctx.req.bearer_token()).await?;   // your code
    ctx.req.insert_extension(CurrentUser { id: user.id, tenant_id: user.tenant_id });
    Ok(ctx)
}

async fn visible_comments(mut ctx: IncludeQuery) -> HookResult<IncludeQuery> {
    let user = ctx.req.extension::<CurrentUser>().ok_or_else(|| Halt::from(ApiError::unauthorized("auth.required", "Login required")))?;
    ctx.query.where_eq(comments::TENANT_ID, user.tenant_id)?;
    Ok(ctx)
}
```

- On a cached endpoint, an include hook that filters by the session needs a cache scope that
  names the session ([cache.md](cache.md)); otherwise one caller's rows reach another.
- `--explain` shows each include with its `where`, `limit N per parent` / `unlimited (why)` and
  `before_query` hooks.

## Cursor pages: `cursor_paginate`

Keyset pagination: each page starts after (or before) a row, not at a row number. No `COUNT(*)`
and no OFFSET, so page 1000 costs what page 1 costs, and rows inserted or deleted while a client
scrolls do not make it see a row twice or miss one.

```rust
api.cursor_secret(&kervan::env::required("KERVAN_CURSOR_SECRET")?); // at least 32 bytes, the same on every server

let feed = api.resource("feed", &posts::TABLE);
feed.cursor_paginate(PAGINATE_DEFAULTS)
    .order([desc(posts::CREATED_AT)])           // required; the primary key is added last
    .sortable([posts::TITLE, posts::PUBLISHED_AT]) // optional: ?sort= may pick these instead
    .filter(posts::USER_ID, [Op::Eq]);
```

```
GET /api/feed?per_page=20                first page
GET /api/feed?per_page=20&after=<next>   the page after
GET /api/feed?per_page=20&before=<prev>  the page before
GET /api/feed?per_page=20&last=true      the last page
```

```json
{ "data": [ ... ], "pagination": { "perPage": 20, "next": "eyJz...", "previous": null, "hasNext": true, "hasPrevious": false } }
```

- `next` is the cursor of the page's last row, `previous` of its first row. Each is `null` when
  there is no page that way (`next` on the last page, `previous` on the first). Rows are always in
  the list's order, whichever way the client moves.
- A cursor is opaque text: send it back as it came. It holds the order and the row's values in the
  order columns, signed with the cursor secret (keyed BLAKE3). A cursor that was changed, signed
  with another secret, or made for another `sort` is `400 page.cursor`; the client starts again
  from the first page. Rotating the secret does the same to every cursor clients hold.
- More than one of `after`, `before`, `last` is `400 page.cursor_conflict`; `page` is
  `400 query.not_enabled` (no page numbers here).
- The order is `.order([..])` or the client's `?sort=` (if `sortable`), then the primary key, so
  it is total. NULLs come last in both directions, as in every Kervan query; nullable order
  columns work.
- No `total`. A count is a separate endpoint or custom route.
- `fields`, `q`, `with`, `trashed`, `where_eq`, `.under(..)` and hooks work as on `paginate`.
  `fields` may leave out the order columns: Kervan reads whole rows, so the cursor is still made.
- Give the database an index on the order columns plus the key (`(created_at, id)`), or every
  page sorts the table. `--explain` prints the index the endpoint wants. With one direction and
  no nullable column the condition is a row comparison (`(created_at, id) < ($1, $2)`) that such
  an index serves directly.
- Build errors: no `.order(..)` `KERVAN-E080`; no cursor secret, or one under 32 bytes
  `KERVAN-E081`; a JSON or binary order/sortable column `KERVAN-E082`.
