# Search

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

Full-text search through an external engine. Three explicit parts: the index (which columns go
to the engine), the sync line on every write, and the search endpoint.

```rust
// src/search.rs: one const per index
pub const POSTS_INDEX: SearchIndex = SearchIndex::new("posts", &posts::TABLE)
    .fields(&[posts::TITLE, posts::BODY])   // searched text (text, varchar or enum columns)
    .weights(&[(posts::TITLE, 3)])          // optional: a title match ranks higher (1 to 10)
    .keys(&[posts::USER_ID, posts::PUBLISHED]) // kept for filters only (parent link, where_eq, q)
    .soft_delete(posts::DELETED_AT);         // required when the resource soft-deletes (E050)

// lib.rs / main.rs: the engine (feature `opensearch`), once on the Api
api.search_engine(OpenSearch::connect(&std::env::var("SEARCH_URL")?)?.index_prefix("blog"));
// after build, in main: indexes are never created by themselves
app.ensure_search_indexes().await?;          // or `cargo run -- kervan search create`

// tables/posts.rs
posts.insert().fillable([..]).sync_search(&POSTS_INDEX);
posts.update().fillable([..]).sync_search(&POSTS_INDEX);
posts.delete().sync_search(&POSTS_INDEX);    // a soft delete removes the document
posts.search(&POSTS_INDEX, PerPage { default: 10, min: 1, max: 50 })   // GET /posts/search?text=..
    .fields([ID, TITLE])
    .include(AUTHOR, public_user())
    .filter(USER_ID, Ops::EQUALITY)          // ?q={"user_id":7}: keys only (E051)
    .highlight([TITLE])                      // `_highlight` on each row (E052: fields only)
    .where_eq(PUBLISHED, true);              // PUBLISHED must be in the index's keys (E048)
```

- **Row scopes ("Row scopes" in [access.md](access.md)) reach the engine too**, OR groups included, so pages and `total` count
  only rows the client may see. Every column a scope names must be one of the index's `keys`, of
  a type the engine can match with that operator; otherwise the search is a 500 that names the
  column (a scope's columns are known only when it runs). A `where_in_select` is read from the
  database first (one query each) and sent as a list. `Scope::none()` asks the engine nothing and
  answers an empty page.

- **Document = primary key + `fields` + `keys`.** No other column is sent. A column hidden by a
  view on that table is refused (`KERVAN-E049`) unless allowed on purpose:
  `.allow_hidden(&[(EMAIL, "<why>")])`.
- **Sync cannot be forgotten:** every `insert`, `upsert`, `update`, `patch`, `delete` and
  `force_delete` on an indexed table has `.sync_search(&INDEX)` or `.skip_search_sync("<why>")`
  (`KERVAN-E046`). Both come from `ChangingEndpoint` (in the prelude).
- **After the commit, in the background.** A rolled-back request sends nothing. One worker
  re-reads the row at send time and sends its current state (or a removal if it is gone or
  soft-deleted), so changes cannot arrive out of order. Engine errors are retried (0.5 s, 2 s,
  8 s), then logged with `tracing::error!`; the client's response never waits for the engine.
  The index is **eventually consistent**: a search right after a write may not see it yet.
- **The database decides.** The engine returns ids and a total; the rows are read with
  `WHERE pk IN (ids)` plus every condition of the endpoint (parent, soft delete, `where_eq`,
  `before_query` hooks). Ids the database does not confirm are dropped, so a page can hold fewer
  rows than `per_page`; a stale index can hide a row, never show a wrong one.
- **Query string:** `text` (required, at most 200 characters), `page`, `per_page`, and `fields` /
  `with` / `q` / `sort` when opened. No `trashed` (`KERVAN-E051`). `page * per_page` above
  10 000 is a 400.
- **`sort` on a search endpoint:** `.sortable([CREATED_AT])` and `.default_sort([desc(CREATED_AT)])`,
  `?sort=-created_at`, as on `paginate`. The engine sorts (pages are cut there): the asked columns,
  then relevance, then the primary key; missing and `null` values last in both directions. Without
  `sort` and `default_sort`: relevance, best first. Only the index's `keys` of a type the engine
  orders like the database: integer, bigint, real, timestamp, date, time, boolean. Text, varchar, enum, uuid
  and decimal keys, and `fields`, are `KERVAN-E051` (the engine would order text by bytes, not by
  the database's collation, and decimals as text).
- **`q` on a search endpoint** has the same syntax as on `paginate` ("Query language" in [queries.md](queries.md)). It is sent to
  the engine (so `total` and pages are right) and applied again by the database. Only columns in
  the index's `keys`, no `filter_related`, and only operators the engine compares as the
  database does (`KERVAN-E051`): numbers (`Integer`, `BigInt`, `Real`), `Date` and `Time` take `=`, `<>`, `<`,
  `<=`, `>`, `>=`, `in`, `not in`, `between`, `not between`, `is null`, `is not null`; booleans,
  text, enums and UUIDs only `=`, `<>`, `in`, `not in`, `is null`, `is not null`; other types
  none. Text keys match exactly in the engine; on a case-insensitive MySQL collation a row that
  differs only in case is not found.
- **The text is never a query language.** It goes to the engine as plain words (one
  `multi_match` per word; every word must match, each in any of the fields). `*`, `AND`, `title:x` or a regex are ordinary words. Small typos match
  (a word of 3–5 letters may differ by one letter, a longer one by two); `.exact()` on the index
  turns that off.
- **Weights:** `.weights(&[(TITLE, 3)])` on the index makes a word in the title count three
  times a word in another field (1 to 10, fields only, `KERVAN-E047`). It changes the order,
  not which rows match, and needs no reindex.
- **Highlight:** `.highlight([TITLE])` on the endpoint adds `_highlight` to every row:
  `{"title": [[{"text": "Learn "}, {"text": "Rust", "match": true}]]}`, a list of fragments, each
  a list of parts. Plain text, never HTML: the client marks the parts. Kervan marks the value in
  the response (after the view and `?fields=`), not the engine's copy, with the same word and
  typo rules as the search. A value up to 150 characters is one fragment; a longer one gives up
  to 3 fragments around the matches. A field left out of the response, or without a matching
  word, has no key. Only the index's `fields` (`KERVAN-E052`).
- **Engine down:** the search endpoint answers `503 search.unavailable` (reason only in the
  log); every other endpoint works, writes included.
- **Hooks and custom routes** that change an indexed row themselves (`raw_execute`, another
  table) sync it by hand: `ctx.db.sync_search(&POSTS_INDEX, id);`. Inside a transaction it waits
  for the commit and is dropped on a rollback. Bulk changes: run a reindex.
- **Engines.** `OpenSearch` (cargo feature `opensearch`; `http(s)://user:pass@host:9200`;
  TLS verified with rustls; 2 s connect and 5 s request timeouts; `.ca_certificate_pem(pem)` for a
  private CA). `MemoryEngine` (in the process; for tests). Another engine implements the
  `kervan::search::SearchEngine` trait and is passed to `api.search_engine(..)`. It must apply
  every field of `SearchQuery`, `sort` included (asked columns, then relevance, then id; nulls
  last): Kervan has no fallback for an engine that ignores one.
- **Index management** (`cargo run -- kervan search ...`, or the `BuiltApp` methods):
  `create` (`ensure_search_indexes`: creates missing indexes), `reindex <name>`
  (`reindex_search`: rebuilds from the database in primary key order, soft-deleted rows left
  out, and swaps the new index in at the end; searches keep working meanwhile), `check`
  (`check_search_indexes`: the engine's mapping matches the definition; fails for CI).
- `--explain` shows `search.engine` (with weights and `+ q`), `query.fetch` and, with
  `.highlight(..)`, `search.highlight` on the search endpoint, and `search.sync` after the commit
  on writes.
- Golden example: `golden/src/search.rs` and `golden/src/tables/posts.rs`.
