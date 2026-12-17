# Cache

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

```rust
// src/cache.rs: who shares an entry. Consts, defined once.
pub const PER_CALLER: CacheScope = CacheScope::new("per_caller")
    .cookie("session")                          // one cookie, not the whole Cookie header
    .header("authorization")
    .from("language", response_language);       // a name for --explain, fn(&Request) -> Option<String>
pub const PUBLIC: CacheScope = CacheScope::new("public").from("language", response_language);

fn response_language(req: &Request) -> Option<String> {
    Some(req.language().to_string())            // the language Kervan picked, not the raw header
}

// once, on the Api: the default scope, then the others
api.cache_store(MemoryStore::new()).cache_scopes(PER_CALLER, [PUBLIC]);

users.list_all().cache(Cache::ttl(300));                    // paginate, list_all and show only; PER_CALLER
tags.list_all().cache(Cache::ttl(600).scope(PUBLIC));       // another scope: said on the line
users.show().cache(Cache::ttl(60).prefix("my-api").without_header());
```

- Time-based: a `200` response is kept for `ttl` seconds, then the next request runs the handler
  again. Errors and other statuses are never kept.
- A hit returns the stored response **without running the handler**: no query, no hooks, no
  `after_commit_event`. Middlewares still run first, so a rejected request (401, 429) is never
  answered from the cache.
- **Scopes decide who shares an entry.** The key is the method, path and query string, plus what
  the endpoint's `CacheScope` names, and nothing else: Kervan adds no header, cookie or address
  by itself. Parts: `.header(name)` (all its values), `.cookie(name)` (that one cookie),
  `.ip()` (`req.client_ip()`), `.from("name", fn)` (any value from the request, e.g. what a middleware
  stored with `insert_extension`). A missing header, cookie or address is an empty value, so
  clients without it share one entry. A `.from(..)` that returns `None` skips the cache for that
  request (`X-Kervan-Cache: Bypass`: not read, not stored).
- A scope with no parts is shared by every client: `CacheScope::new("everyone")`. There is no
  special "shared" kind; what a scope reads decides who shares.
- An endpoint that reads a table with a row scope ("Row scopes" in [access.md](access.md)), its own or an include's or a parent's,
  cannot use a cache scope with no parts (`KERVAN-E085`): one client's rows would reach another.
  Kervan cannot tell which part names the caller, so pick one that does (a session cookie, the
  authorization header, `.from(..)`).
- `api.cache_scopes(default, [others])` is required with `.cache(..)`. Every cached endpoint uses
  the default unless it says `.scope(X)`; `X` must be in the list. The scope name is part of the
  key, so two scopes never share an entry.
- Choose the parts for your app. A suggestion, not a default: the session cookie or
  `authorization` (whatever says who asks), and the response language when the app has more
  than one (`.from(..)` with `req.language()`, since the raw `Accept-Language` has many
  spellings). `user-agent`, `referer` and `origin` split the entries and are rarely needed.
- A session read from anywhere (a cookie, a header like `X-Api-Key`, the address, the database)
  is safe once the scope names it. An endpoint whose answer depends on who asks must not use a
  scope that leaves the caller out.
- Stored keys are `<prefix>:<scope name>:<hash>`: the parts are hashed with the store's secret
  (keyed BLAKE3, 256 bits), so the store never holds cookies, tokens or addresses. `MemoryStore`
  draws its secret at random. The parts in clear are logged only at
  `RUST_LOG=kervan::cache=trace` (they may hold secrets: never in production).
- A response that sets a cookie (`Set-Cookie`) is never stored.
- A plain `Cache::ttl(..)` is **time-based**: writes do not clear it, so a changed row is seen
  only after the entry expires.
- `Cache::ttl(..).tagged()` is **tag-based**: the entry remembers the tables it read (its own, every
  table an include can load, related-filter tables and parent tables). A writing endpoint with
  `.invalidate_cache()` removes, after a successful request and its commit, every tagged entry
  that read its table:

```rust
posts.list_all().include(AUTHOR, public_user()).cache(Cache::ttl(300).tagged());
users.patch().fillable([NAME]).invalidate_cache();     // clears the posts list too (via AUTHOR)
users.insert().skip_cache_invalidation("a new user changes no post");
```

- **Invalidation cannot be forgotten:** when a table is read by a tagged cache, every `insert`,
  `upsert`, `update`, `patch`, `delete` and `force_delete` on it must have `.invalidate_cache()` or
  `.skip_cache_invalidation("<why>")`; otherwise the build fails (`KERVAN-E043`). These two methods
  come from the `ChangingEndpoint` trait (in the prelude).
- A hook or custom route that writes to a cached table itself (`ctx.db.raw_execute`, or a table
  other than the endpoint's) clears it by hand: `ctx.db.invalidate_cache(&users::TABLE).await;`. Inside
  a transaction this waits for the commit and is dropped on a rollback; outside one it runs at
  once. Without `api.cache_store(..)` it does nothing (nothing is cached). Kervan cannot see such
  writes, so forgetting this line is not a build error; the ttl is the safety net.
- Golden example: `golden/src/tables/tags.rs` (a tagged paginate, every write invalidates).
- Response header `X-Kervan-Cache: Hit | Missed | Bypass` (leave it out with `.without_header()`).
- `MemoryStore` lives in the process: each server process has its own entries and a restart
  empties them. It keeps at most 10 000 entries.
- `RedisStore` (cargo feature `redis`: `kervan = { version = "..", features = ["redis"] }`) is
  shared by every server process: entries, tags and invalidations included. See "Redis" below.
- `.cache(..)` or `.invalidate_cache()` without `api.cache_store(..)`, a `RedisStore` without
  `.key_secret(..)`, or `Cache::ttl(0)`, is `KERVAN-E040`. No `cache_scopes(..)`, a `.scope(X)`
  not in the list, a name used twice, or a header or cookie name no request can carry, is
  `KERVAN-E055`.
- `--explain` shows `cache.lookup` (with the scope and its parts) after the middlewares, and
  `cache.invalidate` after the commit.
