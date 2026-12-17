+++
title = "Filter operators"
description = "Every ?q= operator, one by one: how to allow it, the SQL it runs, what it finds, and the error a client gets."
+++

This page lists every operator a client can use in `?q=`. For each one it shows how an endpoint
allows it, the SQL it runs, a few filters with the rows they find, and the errors a client gets.
How conditions join (AND, OR, groups) and how to filter on a related table is on
[Querying](03-querying.md#filters).

Every example on this page is also a test (`crates/kervan/tests/integration/filter_reference.rs`)
that runs on SQLite, PostgreSQL and MySQL, so the results shown are what Kervan does.

## The example table

All examples query this endpoint, sorted by `id`:

```rust
users
    .paginate(PerPage { default: 20, min: 1, max: 20 })
    .default_sort([asc(ID)])
    .filter(ID, Ops::SET)
    .filter(NAME, Ops::TEXT)
    .filter(AGE, Ops::COMPARE)
    .filter(AGE, Ops::RANGE)
    .filter(AGE, Ops::SET)
    .filter(AGE, Ops::NULLS)
    .filter(CREATED_AT, Ops::COMPARE)
    .filter(CREATED_AT, Ops::RANGE)
    .filter(CREATED_AT, Ops::NULLS);
```

`name` is `VARCHAR(50) NOT NULL`, `age` is a nullable `INT`, `created_at` a nullable timestamp.
The table holds these rows:

| id | name | age | created_at |
|---|---|---|---|
| 1 | Ada | 36 | 2026-01-10T09:00:00Z |
| 2 | Grace | 85 | 2026-03-01T12:00:00Z |
| 3 | Linus | null | null |
| 4 | adam | 18 | 2026-02-15T08:30:00Z |
| 5 | 50% off | 50 | null |
| 6 | 500 off | 60 | null |
| 7 | a_b | 25 | null |
| 8 | axb | 40 | null |

## How to read the entries

- **Filter** is the value of `q`. In a URL it is percent-encoded:
  `{"age":36}` is sent as `?q=%7B%22age%22%3A36%7D`. The
  [JavaScript client](../05-api-and-clients/05-js-client.md) encodes it for you.
- **Result** is the names of the rows found, in `id` order, or the error: its `code` and its
  English `message`, always with status `400`.
- **SQL** is the condition Kervan adds to the `WHERE`. Values are always bound parameters
  (`?`), never written into the SQL text.

## Rules every operator follows

- **Closed until opened.** A column takes only the operators its endpoint lists. Anything else
  is `400 filter.operator_not_allowed`, and the message lists what is allowed.
- **Values have the column's type.** A value is converted to the column type before the query
  runs, with the same checks a request body gets. JSON types count: `"36"` is a string, so an
  integer column refuses it. Timestamps are RFC 3339 with an offset (`2026-01-10T09:00:00Z`),
  dates are `YYYY-MM-DD`.
- **`NULL` never matches a comparison.** A row whose column is `NULL` is not found by `=`,
  `$not`, `$gt`, `$notIn`, `$notBetween` or `$notLike`. That is how SQL works, and it is
  often a surprise with the negative operators: `{"age.$not":36}` does not find Linus, whose
  age is unknown. To include those rows, ask for them with OR:
  `[{"age.$not":36},{"$or.age":null}]`.
- **Several conditions on one column join with AND.** `{"age.$gte":18,"age.$lt":40}` is
  `age >= 18 AND age < 40`.
- **The filter only narrows.** It is joined with AND to what the endpoint already requires (the
  parent, soft delete, `.where_eq`, row scopes, hooks), so no operator can show more rows.

## Allowing operators

`.filter(column, ops)` opens operators on a column of the resource table, and
`.filter_related(relation, column, ops)` on a column of a related table. `ops` is a list of
`Op` values, or one of the ready-made `Ops` groups. Calling `.filter` again for the same column
adds operators.

| `Op` | Suffix | SQL |
|---|---|---|
| `Op::Eq` | none | `col = ?` |
| `Op::NotEq` | `.$not` | `col <> ?` |
| `Op::Null` | none, with `null` | `col IS NULL` |
| `Op::NotNull` | `.$not`, with `null` | `col IS NOT NULL` |
| `Op::Gt`, `Op::Gte`, `Op::Lt`, `Op::Lte` | `.$gt`, `.$gte`, `.$lt`, `.$lte` | `col > ?`, `>=`, `<`, `<=` |
| `Op::In`, `Op::NotIn` | `.$in`, `.$notIn` | `col IN (?, ..)`, `col NOT IN (?, ..)` |
| `Op::Between`, `Op::NotBetween` | `.$between`, `.$notBetween` | `col BETWEEN ? AND ?`, `col NOT BETWEEN ? AND ?` |
| `Op::Like`, `Op::NotLike` | `.$like`, `.$notLike` | `col LIKE ? ESCAPE '\'`, `col NOT LIKE ? ESCAPE '\'` |
| `Op::ILike`, `Op::NotILike` | `.$iLike`, `.$notILike` | PostgreSQL `col ILIKE ? ESCAPE '\'`; MySQL `LOWER(col) LIKE LOWER(?) ESCAPE '\'` |

| Group | Operators |
|---|---|
| `Ops::EQUALITY` | `=`, `<>` |
| `Ops::COMPARE` | `=`, `<>`, `>`, `>=`, `<`, `<=` |
| `Ops::RANGE` | `between`, `not between` |
| `Ops::SET` | `in`, `not in` |
| `Ops::NULLS` | `is null`, `is not null` |
| `Ops::TEXT` | `=`, `<>`, `like`, `not like` |
| `Ops::TEXT_CI` | `ilike`, `not ilike` |

`null` is its own operator. A column whose list has no `Op::Null` refuses `{"col": null}`,
even when it allows `=`. Add `Ops::NULLS` when clients may ask for empty values.

Some lists can never work, and the app does not start with them:

| Code | When | Message |
|---|---|---|
| `KERVAN-E012` | a LIKE operator on a column that is not text | `filter: like is only allowed on string columns, but age is integer.` |
| `KERVAN-E014` | `$iLike` or `$notILike` on SQLite, which has no `ILIKE` | `filter: ilike on name is not available on SQLite.` |
| `KERVAN-E015` | `>`, `>=`, `<`, `<=`, `between` on a `NUMERIC` column on SQLite, which would compare it as text | `filter: > on price would compare NUMERIC as text on SQLite.` |

## `=` (no suffix)

```rust
.filter(AGE, [Op::Eq])          // also in Ops::EQUALITY, COMPARE, TEXT
```

The column equals the value. SQL: `age = ?`.

| Filter | Result |
|---|---|
| `{"age":36}` | Ada |
| `{"name":"Grace"}` | Grace |
| `{"created_at":"2026-01-10T09:00:00Z"}` | Ada |
| `{"created_at":"2026-01-10T10:00:00+01:00"}` | Ada (the same moment, in another offset) |
| `{"age":"36"}` | `filter.value`: Invalid filter value for age: The age must be an integer. |
| `{"age":36.5}` | `filter.value`: Invalid filter value for age: The age must be an integer. |
| `{"created_at":"2026-01-10"}` | `filter.value`: Invalid filter value for created_at: The created_at must be an RFC 3339 timestamp. |

On text, `=` compares the way the database does:

| Filter | SQLite | PostgreSQL | MySQL |
|---|---|---|---|
| `{"name":"ada"}` | (none) | (none) | Ada |

SQLite and PostgreSQL compare text exactly. MySQL follows the column's collation, and the
default one (`utf8mb4_0900_ai_ci`) ignores case. For a search that ignores case on every
database, use [`$iLike`](#ilike-notilike) on PostgreSQL and MySQL, or store a lower-case copy
of the column.

`filter.value` has the params `field` and `type`, the code of the type error (`type.integer`
above).

## `null` (no suffix)

```rust
.filter(AGE, [Op::Null])        // also in Ops::NULLS
```

A `null` value asks for rows where the column is empty. SQL: `age IS NULL`. It is never
`age = NULL`, which matches nothing in SQL.

| Filter | Result |
|---|---|
| `{"age":null}` | Linus |
| `{"created_at":null}` | Linus, 50% off, 500 off, a_b, axb |
| `{"name":null}` | `filter.operator_not_allowed`: The filter `name is null` is not allowed. Allowed on name: =, <>, like, not like |
| `{"age.$gt":null}` | `filter.null_operator`: null is only allowed with = and $not. |

## `.$not`

```rust
.filter(AGE, [Op::NotEq])       // also in Ops::EQUALITY, COMPARE, TEXT
.filter(AGE, [Op::NotNull])     // .$not with null; also in Ops::NULLS
```

The column is not the value. SQL: `age <> ?`. With `null`, the column has a value:
`age IS NOT NULL`.

| Filter | Result |
|---|---|
| `{"age.$not":36}` | Grace, adam, 50% off, 500 off, a_b, axb |
| `{"name.$not":"Ada"}` | Grace, Linus, adam, 50% off, 500 off, a_b, axb |
| `{"age.$not":null}` | Ada, Grace, adam, 50% off, 500 off, a_b, axb |
| `[{"age.$not":36},{"$or.age":null}]` | Grace, Linus, adam, 50% off, 500 off, a_b, axb |

The first line has no Linus: his age is `NULL`, and `NULL <> 36` is not true. The last line
asks for him with OR.

## `.$gt`, `.$gte`, `.$lt`, `.$lte`

```rust
.filter(AGE, [Op::Gt, Op::Gte, Op::Lt, Op::Lte])   // all in Ops::COMPARE
```

Greater than, greater than or equal, less than, less than or equal. SQL: `age > ?`, `age >= ?`,
`age < ?`, `age <= ?`. Use them on numbers, dates, times and timestamps.

| Filter | Result |
|---|---|
| `{"age.$gt":50}` | Grace, 500 off |
| `{"age.$gte":50}` | Grace, 50% off, 500 off |
| `{"age.$lt":25}` | adam |
| `{"age.$lte":25}` | adam, a_b |
| `{"age.$gte":18,"age.$lt":40}` | Ada, adam, a_b |
| `{"created_at.$gte":"2026-02-01T00:00:00Z"}` | Grace, adam |
| `{"created_at.$lt":"2026-02-15T08:30:00Z"}` | Ada |
| `{"name.$gt":"B"}` | `filter.operator_not_allowed`: The filter `name >` is not allowed. Allowed on name: =, <>, like, not like |

`Ops::TEXT` has no comparisons. You can allow them on a text column, but text order depends on
the database's collation, so the same filter may find different rows on each database.

For "from this moment up to that one", `$gte` with `$lt` (the fifth line) is usually what you
want: unlike `$between`, the end is not included, so back-to-back ranges never share a row.

## `.$in`, `.$notIn`

```rust
.filter(ID, [Op::In, Op::NotIn])    // Ops::SET
```

The column is one of the values, or none of them. SQL: `id IN (?, ?, ?)`,
`id NOT IN (?, ?, ?)`. The value is a JSON array of 1 to 100 values, each of the column's type.

| Filter | Result |
|---|---|
| `{"id.$in":[1,3,99]}` | Ada, Linus (no row has id 99; that is not an error) |
| `{"id.$in":[2,2,2]}` | Grace (a repeated value counts once) |
| `{"age.$notIn":[36,85]}` | adam, 50% off, 500 off, a_b, axb (not Linus: his age is `NULL`) |
| `{"id.$in":[]}` | `filter.in_values`: id needs an array of 1 to 100 values. |
| `{"id.$in":5}` | `filter.in_values`: id needs an array of 1 to 100 values. |
| `{"id.$in":[1,"2"]}` | `filter.value`: Invalid filter value for id: The id must be an integer. |

A list of 101 values is `filter.in_values` too. Its params are `field` and `max` (100). A list
cannot hold `null`: to include empty values, add `{"$or.age":null}` in a group as shown under
[`$not`](#not).

## `.$between`, `.$notBetween`

```rust
.filter(AGE, [Op::Between, Op::NotBetween])   // Ops::RANGE
```

The column is inside the range, or outside it. Both ends are included. SQL:
`age BETWEEN ? AND ?`, `age NOT BETWEEN ? AND ?`. The value is a JSON array of exactly two
values, `[from, to]`.

| Filter | Result |
|---|---|
| `{"age.$between":[25,50]}` | Ada, 50% off, a_b, axb (25 and 50 are included) |
| `{"age.$between":[50,25]}` | (none): `from` must come first |
| `{"age.$notBetween":[25,50]}` | Grace, adam, 500 off (not Linus) |
| `{"created_at.$between":["2026-01-01T00:00:00Z","2026-02-28T23:59:59Z"]}` | Ada, adam |
| `{"age.$between":[25]}` | `filter.between_values`: age needs exactly two values: [from, to]. |
| `{"age.$between":[25,50,75]}` | `filter.between_values`: age needs exactly two values: [from, to]. |

A reversed range is not an error. It finds no row, as SQL does. `filter.between_values` has
the param `field`.

## `.$like`, `.$notLike`

```rust
.filter(NAME, [Op::Like, Op::NotLike])   // also in Ops::TEXT
```

The text matches a pattern. SQL: `name LIKE ? ESCAPE '\'`, `name NOT LIKE ? ESCAPE '\'`.

`*` is the only wildcard and stands for any text, empty included. Everything else matches
itself, including `%` and `_`, which are wildcards in SQL. Kervan escapes them, so a client can
look for "50%" without matching "500". A pattern without `*` must match the whole text.

| Filter | Result |
|---|---|
| `{"name.$like":"*off"}` | 50% off, 500 off (ends with "off") |
| `{"name.$like":"50%*"}` | 50% off (not 500 off: `%` is a plain character) |
| `{"name.$like":"a_b"}` | a_b (not axb: `_` is a plain character) |
| `{"name.$like":"G*e"}` | Grace (starts with G, ends with e) |
| `{"name.$like":"Gra"}` | (none): without `*`, the whole name must match |
| `{"name.$notLike":"*off"}` | Ada, Grace, Linus, adam, a_b, axb |
| `{"name.$like":5}` | `filter.like_text`: name needs a text value. |
| `{"age.$like":"3*"}` | `filter.operator_not_allowed`: The filter `age like` is not allowed. Allowed on age: =, <>, >, >=, <, <=, between, not between, in, not in, is null, is not null |

Whether case matters depends on the database:

| Filter | SQLite | PostgreSQL | MySQL |
|---|---|---|---|
| `{"name.$like":"ada*"}` | Ada, adam | adam | Ada, adam |

SQLite's `LIKE` ignores case for ASCII letters. PostgreSQL's never ignores case. MySQL follows
the column's collation. Use `$iLike` when case must not matter.

A pattern that starts with `*` cannot use an index, so the database reads every row. On a big
table, prefer patterns that start with text (`Ada*`), or [search](08-search.md).

`filter.like_text` has the param `field`. A LIKE operator on a column that is not text stops
the app at startup (`KERVAN-E012`).

## `.$iLike`, `.$notILike`

```rust
.filter(NAME, Ops::TEXT_CI)     // [Op::ILike, Op::NotILike]; PostgreSQL and MySQL
```

Like `$like`, but case never matters, on every database that has it. SQL on PostgreSQL:
`name ILIKE ? ESCAPE '\'`. On MySQL: `LOWER(name) LIKE LOWER(?) ESCAPE '\'`. The same `*` rule
applies, and `%` and `_` are plain characters. The examples below run on PostgreSQL and MySQL:

| Filter | Result |
|---|---|
| `{"name.$iLike":"ADA*"}` | Ada, adam |
| `{"name.$iLike":"*OFF"}` | 50% off, 500 off |
| `{"name.$notILike":"a*"}` | Grace, Linus, 50% off, 500 off |
| `{"name.$iLike":"A_B"}` | a_b |
| `{"name.$iLike":7}` | `filter.like_text`: name needs a text value. |

SQLite has no `ILIKE`, so `Ops::TEXT_CI` stops the app there (`KERVAN-E014`). On SQLite,
`$like` already ignores case for ASCII letters.

## Errors

Every mistake in a filter is a `400`. The body has a stable `code`, an English `message`, and
`params` where the table says so:

| Code | When | Example filter | Message | Params |
|---|---|---|---|---|
| `filter.syntax` | `q` is not JSON | `not json` | The `q` parameter is not valid JSON. | |
| `filter.shape` | `q` is not an object or an array | `"age"` | The filter must be a JSON object or array. | |
| `filter.empty_group` | an empty object or array | `[]` | A filter group is empty. | |
| `filter.too_deep` | more than 6 levels of groups | `[[[[[[[{}]]]]]]]` | The filter is nested too deeply (more than 6 levels). | `max` |
| `filter.too_many` | more than 40 conditions | 41 conditions | The filter has too many conditions (more than 40). | `max` |
| `filter.ambiguous` | AND and OR on one level | `{"age":36,"$or.name":"Grace","id.$in":[1]}` | Ambiguous filter: AND and OR are mixed at the same level. Group conditions with arrays, e.g. `[{"a":1},[{"$or.b":2},{"c":3}]]` | |
| `filter.field_name` | a name a column cannot have | `{"name; DROP TABLE users":1}` | A filter field name is not valid. | |
| `filter.unknown` | a column the table does not have | `{"nope":1}` | The filter names a column the table does not have. | |
| `filter.not_allowed` | a column the endpoint does not filter on | `{"email":"u0@x.io"}` | Filtering on this field is not allowed on this endpoint. | |
| `filter.unknown_operator` | a suffix that does not exist | `{"age.$eq":36}` | The filter uses an unknown operator. | |
| `filter.operator_not_allowed` | an operator the column does not allow | `{"name.$gt":"B"}` | The filter `name >` is not allowed. Allowed on name: =, <>, like, not like | `field`, `operator`, `allowed` |
| `filter.null_operator` | `null` with an operator other than `=` and `$not` | `{"age.$gt":null}` | null is only allowed with = and $not. | |
| `filter.value` | a value that does not fit the column | `{"age":"36"}` | Invalid filter value for age: The age must be an integer. | `field`, `type` |
| `filter.in_values` | `$in` or `$notIn` without 1 to 100 values | `{"id.$in":[]}` | id needs an array of 1 to 100 values. | `field`, `max` |
| `filter.between_values` | `$between` or `$notBetween` without two values | `{"age.$between":[25]}` | age needs exactly two values: [from, to]. | `field` |
| `filter.like_text` | a LIKE operator with a value that is not text | `{"name.$like":5}` | name needs a text value. | `field` |
| `filter.binary` | a filter on a binary column | | Filtering on binary column … is not supported. | `field` |

A message never repeats text the client wrote that is not a column name of the table, so it
is safe to show. Every error code of Kervan is on the [errors page](../05-api-and-clients/03-errors.md).
