+++
title = "Caching"
description = "Keep read responses for a while: cache scopes say who shares an entry, tags let writes clear it."
+++

`paginate`, `list_all` and `show` can keep their `200` responses for a fixed time. The app
needs a store, and it must say **who shares an entry**.

## Who shares an entry

A cached answer skips the handler: no query and no hooks run. So if the answer depends on who
asks, the key must tell callers apart, or one caller gets another's rows. Kervan never guesses
what identifies a caller. You write it as a **cache scope**: the parts of the request that go into
the key. The golden project has two:

```rust golden=src/cache.rs#cache_scopes
```

A scope can read a header (`.header(name)`), one cookie (`.cookie(name)`), the client address
(`.ip()`), or anything your function finds on the request (`.from("name", fn)`), such as the user a
middleware stored with `insert_extension`. When that function returns `None`, the request skips
the cache. A scope that reads nothing is shared by every client. Besides the scope's parts, the
key holds only the method, the path and the query string.

## Registering scopes

Register the scopes once. The first is the default for every cached endpoint; another one is
named on the endpoint line:

```rust
api.cache_store(MemoryStore::new()).cache_scopes(PER_CALLER, [PUBLIC]);
users.list_all().cache(Cache::ttl(300));                  // seconds; PER_CALLER
tags.paginate(PAGINATE_DEFAULTS).cache(Cache::ttl(600).scope(PUBLIC));
```

Which parts to use is your decision. A good start is the session cookie or the `Authorization`
header, plus the response language when the app speaks more than one.

## Stores

The store never sees these values in clear: each key is hashed with a secret (keyed BLAKE3).
`MemoryStore` keeps entries in the server process and picks its secret itself. With the `redis`
cargo feature, `RedisStore` shares entries, and their invalidations, between all server
processes. They need one secret, at least 32 bytes:

```rust
let redis = RedisStore::connect(&url).await?
    .key_secret(&kervan::env::required("KERVAN_REDIS_SECRET")?)?;
api.cache_store(redis).cache_scopes(PER_CALLER, [PUBLIC]);
```

If Redis stops answering, requests run without the cache after a one-second timeout.
Middlewares run before the cache, so a request your auth middleware rejects is never answered
from it. A response that sets a cookie is never stored. The response carries
`X-Kervan-Cache: Hit`, `Missed` or `Bypass`.

To see which parts made a key, run with `RUST_LOG=kervan::cache=trace`. The log then shows the
parts in clear, tokens included, so use it in development only. `--explain` shows each cached endpoint's scope and ttl.

## Clearing entries on writes

A plain `Cache::ttl(..)` is time-based: a changed row shows up when the entry expires. Add
`.tagged()` and writes can clear it:

```rust
posts.list_all().include(AUTHOR, public_user()).cache(Cache::ttl(300).tagged());
users.patch().fillable([NAME]).invalidate_cache();
users.insert().skip_cache_invalidation("a new user changes no post");
```

The tagged entry remembers every table it read, included tables too, so patching a user clears
the posts list above. The golden project caches its tag list this way:

```rust golden=src/tables/tags.rs#tags_cache
```

A hook or custom route that writes to a cached table with its own SQL clears it by hand with
`ctx.db.invalidate_cache(&TABLE).await`; inside a transaction, that waits for the commit. Once a table is read by a tagged cache, every endpoint that writes to it
must say what it does with the cache; a missing line stops the build (`KERVAN-E043`). Without a
store, or a Redis store without a secret, `.cache(..)` stops the build too (`KERVAN-E040`);
without cache scopes, it is `KERVAN-E055`.

A cached endpoint that reads a table with a [row scope](../03-business-logic/09-row-scopes.md)
cannot use a cache scope with no parts: one caller's rows would reach another (`KERVAN-E085`).
Use a scope that names the caller, such as their session cookie.
