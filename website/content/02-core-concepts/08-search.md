+++
title = "Search"
description = "Full-text search through OpenSearch: an index per table, a sync line on every write, and a search endpoint."
+++

Kervan can search a table through an external search engine. You write three things: which
columns go to the engine, which endpoints keep it up to date, and the endpoint that searches it.
Kervan never guesses any of them.

## The index

An index is one `const`. `fields` are the text columns that are searched. `keys` are kept only so
the engine can filter on them, for example a parent link or a `where_eq` column. The engine gets
the primary key and these columns, and nothing else.

```rust golden=src/search.rs#index
```

A column that a view hides cannot go into an index by accident: the build fails unless you allow
it with a reason (`.allow_hidden(..)`).

## Keeping it up to date

Every endpoint that writes to an indexed table says what it does with the index: `.sync_search(&INDEX)`,
or `.skip_search_sync("<why>")`. If an endpoint says neither, the app does not build.

```rust
posts.insert().fillable(FIELDS).sync_search(&POSTS_INDEX);
posts.delete().sync_search(&POSTS_INDEX);   // a soft delete removes the document
```

The change is sent **after the commit**, by a background worker. If the request is rolled back,
nothing is sent. The worker reads the row again just before sending, so the engine always gets
the latest saved version, even when a send is retried. If the engine is down, the write still
succeeds: Kervan retries the send three times, then logs an error. `kervan search reindex`
rebuilds an index from the database.

This means the index is **eventually consistent**: a search right after a write may not find the
new row yet.

## The search endpoint

```rust golden=src/tables/posts.rs#search
```

`GET /api/posts/search?text=rust async` returns `{ data, pagination }`, the best match first.
Every word of `text` must match, each in any of the fields. A word in the title ranks higher
here, because the index gives the title a weight of 3 (`.weights(..)`, 1 to 10; it changes only
the order). Small typos still match; call `.exact()` on the index to turn
that off. The text is always plain words: `*`, `AND` or `title:x` are never treated as query
syntax.

`.filter(..)` opens `?q=` with the same JSON as on `paginate`, for example
`?q={"user_id":7}`. Only columns in the index's `keys` can be filtered, so the engine can apply
the filter too and the page count stays right. Numbers, dates and times can be compared (`$gt`, `$between`...);
booleans, text, enums and UUIDs only match exactly (`=`, `$not`, `$in`, `null`).

`.sortable([CREATED_AT])` opens `?sort=-created_at`, as on `paginate`. The engine sorts, because
it cuts the pages: first by the asked columns, then by relevance, then by id. Rows without a value
come last either way. Only the index's `keys` can be sorted, and only numbers, timestamps, dates,
times and booleans: the engine would order text by bytes, not as your database does, so text keys are
refused when the app builds.

`.highlight([TITLE])` adds `_highlight` to each row: the matching words of the title, as plain
parts (`{"text": "Rust", "match": true}`), never HTML. The words are marked in the value the
response shows, so a stale index never shows old text.

The engine only returns ids. Kervan reads the rows from the database with every condition of the
endpoint: the parent, soft delete, `where_eq`, the [row scope](../03-business-logic/09-row-scopes.md)
and your hooks. The row scope also goes to the engine, so its columns must be index `keys`. An id the database does not confirm
is dropped. A stale index can hide a row, but it can never show a row the endpoint would not show.

If the engine is down, this endpoint answers `503`. Every other endpoint keeps working.

## The engine and the indexes

```rust
// Cargo.toml: kervan = { version = "..", features = ["opensearch"] }
api.search_engine(OpenSearch::connect(&url)?.index_prefix("blog"));
```

Indexes are never created on their own. Create them in `main` with
`app.ensure_search_indexes().await?`, or from the command line:

```text
cargo run -- kervan search create          # create the missing indexes
cargo run -- kervan search reindex posts   # rebuild one index from the database
cargo run -- kervan search check           # does the engine match the definitions? (for CI)
```

In tests, use `MemoryEngine` and call `app.search_settled().await` after a write, before
searching. Another engine can implement the `SearchEngine` trait.
