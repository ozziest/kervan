+++
title = "Rate limits"
description = "Answer 429 after too many requests from one client: a RateLimit in your state, checked by a middleware."
+++

A `RateLimit` counts requests per client in fixed windows. Over the limit, it answers
`429` with code `rate_limit.exceeded` and `Retry-After`. You create the limit, keep it
in your state, and check it in a [middleware](../03-business-logic/04-middleware-and-auth.md).

## A limit

Each `RateLimit` value owns its counters, so create each one **once**, in your `AppState`:

```rust golden=src/app.rs#app_state
```

`RateLimit::new("signup", 20, Duration::from_secs(60))` allows 20 requests per client per minute.
The name keeps two limits apart in a shared store.

## Checking it

A middleware checks the limit. The golden project wraps it in a `DocumentedMiddleware`, so the
OpenAPI document lists the `429` and its headers:

```rust golden=src/middlewares.rs#signup_limit
```

```rust
users.insert().middleware(middlewares::signup_limit());
```

Over the limit, the response has `Retry-After`, `X-RateLimit-Limit` and
`X-RateLimit-Remaining: 0`. `.header_prefix("Login")` renames the last two to `X-Login-Limit`
and `X-Login-Remaining`.

## Who counts together

`.key(..)` decides which requests share a counter:

| Key | Counts by |
|---|---|
| `KeyBy::Ip` (default) | the client address, `req.client_ip()` (see below) |
| `KeyBy::Header("x-api-key")` | a header |
| `KeyBy::custom(..)` | anything your function returns, such as a user a middleware stored |

## Behind a proxy or Cloudflare

By default the client address is the TCP peer. Behind nginx, a load balancer or Cloudflare that
is the proxy, and every client would share one counter. Tell Kervan which proxies you trust:

```rust
use kervan::ClientIp;

AppConfig { client_ip: ClientIp::forwarded_for(["10.0.0.0/8"]), ..AppConfig::default() }       // your proxies
AppConfig { client_ip: ClientIp::cloudflare(), ..AppConfig::default() }                         // Cloudflare
AppConfig { client_ip: ClientIp::cloudflare().behind(["10.0.0.0/8"]), ..AppConfig::default() }  // Cloudflare, then your load balancer
```

- Kervan reads a header only when the connection comes from a proxy on the list. A client that
  connects directly and sends `X-Forwarded-For` or `CF-Connecting-IP` keeps its own address.
- `X-Forwarded-For` is read from the right: the first address that is not one of your proxies is
  the client. The leftmost value is written by the client, so it is never trusted.
- `cloudflare()` reads `CF-Connecting-IP`, only from Cloudflare's published ranges
  (`kervan::http::CLOUDFLARE_RANGES`; `.with_ranges([..])` replaces them).
- A range that is not an address or CIDR, or one like `0.0.0.0/0` that trusts everyone, stops the
  app at startup with `KERVAN-E100`.

## Bulk endpoints

A limit counts requests, not rows, so one [bulk request](../02-core-concepts/11-bulk-operations.md)
of 100 items is one hit. Give a bulk endpoint its own `RateLimit`, smaller than the one of its
single-row form, in a middleware built like `signup_limit` above (for example from
`RateLimit::new("bulk", 10, Duration::from_secs(60))` in your `AppState`):

```rust
posts.bulk_delete().max_items(100).middleware(bulk_limit());   // bulk_limit: your own middleware
```

`.max_items(n)` caps the rows of one request; the rate limit caps the requests.

## Several servers

Counters live in the process by default. Two server processes count separately, and a restart
resets them. With the `redis` cargo feature, a `RedisStore` shares them:

```rust
let redis = RedisStore::connect(&kervan::env::required("REDIS_URL")?).await?
    .key_secret(&kervan::env::required("KERVAN_REDIS_SECRET")?)?;
let login = RateLimit::new("login", 5, Duration::from_secs(60))
    .store(redis.clone())?
    .fail_closed();
```

- `.store(..)` returns an error when the store has no `.key_secret(..)`. Redis keys hold a keyed
  BLAKE3 hash of the client key, never the address or header itself. The secret is at least 32
  bytes and the same in every process (`openssl rand -hex 32`).
- When Redis does not answer within one second, the request goes through and a `warn` is logged.
  `.fail_closed()` refuses it with `503` instead: use it where letting a burst through is worse,
  such as a login.
- One `RedisStore` can serve the [cache](01-caching.md) and the limits. `.namespace("my-api")`
  keeps two apps on one Redis apart.
