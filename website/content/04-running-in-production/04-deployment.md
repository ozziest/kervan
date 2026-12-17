+++
title = "Deployment"
description = "What a production Kervan server needs: one binary, its environment, and a short checklist."
+++

A Kervan app is one binary. It needs a database, and optionally Redis and a search engine.
Nothing is generated at runtime: the routes, checks and OpenAPI document come from your code at
startup, and a mistake stops the start with every problem listed.

## Build

```bash
cargo build --release
```

Use the same `Cargo.lock` you test with. The binary has no runtime dependencies besides the
services it connects to.

### In a container

`kervan new` writes a `Dockerfile` and a `.dockerignore`:

- It builds with [cargo-chef](https://github.com/LukeMathWalker/cargo-chef), so the dependencies
  sit in their own layer and are rebuilt only when `Cargo.toml` or `Cargo.lock` change.
- It runs on `gcr.io/distroless/cc-debian13:nonroot`: glibc and the binary, no shell, not root.
- It copies `migrations/`, which `migrate` reads, and sets `APP_HOST=0.0.0.0`.
- The entrypoint is in exec form, so SIGTERM reaches the app and it [stops gracefully](#stopping).

```bash
docker build -t my-api .
docker run --rm -e DATABASE_URL my-api migrate    # a release step, before the new version starts
docker run -p 3000:3000 -e DATABASE_URL my-api
```

`.dockerignore` keeps `.env`, the local database files and `target/` out of the image. The image
builds only from what is inside the project folder, so a `kervan = { path = ".." }` outside it is
not found. Use the crates.io version (`kervan = "0.0.5"`, what `kervan new` writes) for the
image.

## Environment

Your `main.rs` decides which variables it reads. The golden project reads:

| Variable | Used for |
|---|---|
| `DATABASE_URL` | the [database](03-databases.md), with TLS in production |
| `APP_HOST`, `APP_PORT` | where to listen; `localhost` and `3000` by default |
| `ADMIN_TOKEN` | the golden admin middleware (yours will differ) |
| `REDIS_URL`, `KERVAN_REDIS_SECRET` | a shared [cache](01-caching.md) and [rate limits](02-rate-limits.md) |
| `SEARCH_URL` | OpenSearch, for search endpoints |
| `RUST_LOG` | log levels, such as `info` or `kervan=debug` |
| `KERVAN_ENV` | `production` makes development-only features (the inspector) a startup error |

`kervan::env::required("NAME")` fails the start with the variable's name when it is missing.
`kervan::env::or("NAME", "default")` gives a default.

In a container, listen on every interface: `APP_HOST=0.0.0.0`. The default, `localhost`, is
reachable only from inside the container.

## Health checks

One line gives the load balancer two routes:

```rust
api.health("/health").check_search();   // GET /api/health/live, GET /api/health/ready
```

- `/api/health/live` answers 200 while the process runs. Point the liveness probe here: when it
  fails, restart the process.
- `/api/health/ready` answers 200 when the database answers (and the search engine, Redis or your
  own `.check("name", f)` checks, if you list them), and 503 when one does not or a shutdown has
  started. Point the readiness probe or the load balancer's health check here: it stops sending
  traffic, it does not restart.
- The answer lists each check as `ok` or `failed`. Error text, versions and host names stay in
  the log, never in the answer.
- The routes are outside your layers and middlewares, so the load balancer needs no credentials.

## Metrics

`api.metrics("/metrics")` answers in the Prometheus text format: requests by route, method and
status, request durations, the database pool, cache hits and misses, the search queue and events.

```rust
api.metrics("/metrics").middleware(scraper_only);          // your check of the scraper's token
api.metrics("/metrics").public("internal network only");   // or open, with a reason
```

An endpoint with neither stops the start (`KERVAN-E102`): open metrics show every route and how
much it is used. Routes are labelled by their template (`/api/users/{id}`), never by the path a
client sent, so the number of series stays bounded.

## Stopping

`app.run()` stops on SIGTERM, which Docker, Kubernetes and systemd send, or on Ctrl-C:

1. It takes no new connections.
2. It waits for the requests that are running.
3. It waits for running [events](../03-business-logic/01-hooks-and-events.md) and queued search
   syncs.
4. It closes the database pool and returns, so `main` returns.

Steps 2 and 3 together get at most `AppConfig.shutdown_timeout` (30 seconds). What is still
running then is logged as a `warn` and ends with the process; a lost search sync is fixed by
`kervan search reindex`. Keep the timeout below your platform's own: Kubernetes kills a pod
`terminationGracePeriodSeconds` (30 by default) after SIGTERM, Docker after 10 seconds
(`docker stop --time`).

## Migrations

Apply migrations **before** the new version starts: `your-app migrate` (the same binary, with
the `migrate` argument) runs the files that are not applied yet and exits. On PostgreSQL and
SQLite each file runs in a transaction. MySQL commits every `CREATE`, `ALTER` and `DROP` at
once, so a file that fails halfway stays half applied there: keep one change per file. See
[migrations](../02-core-concepts/09-migrations.md). In CI, run `kervan schema check` against a migrated database, so a schema
that changed without a new pull fails the build, not production.

## Search indexes

With OpenSearch, create missing indexes before the first start:

```bash
cargo run --release -- kervan search create
cargo run --release -- kervan search check      # the mappings match your definitions
```

`kervan search reindex <name>` rebuilds an index from the database while searches keep working.

## Checklist

- The database URL uses `sslmode=verify-full` or `ssl-mode=verify-identity`.
- `AppConfig.steps_header` is `false`: the header shows your hooks' names.
- Several server processes share a `RedisStore` for the cache and the rate limits, with one
  `KERVAN_REDIS_SECRET` of at least 32 bytes.
- Behind a load balancer or Cloudflare, `AppConfig.client_ip` names it
  (`ClientIp::forwarded_for([..])` or `ClientIp::cloudflare()`, see
  [rate limits](02-rate-limits.md#behind-a-proxy-or-cloudflare)).
- Behind Cloudflare, the origin accepts only Cloudflare (a firewall on Cloudflare's ranges,
  Authenticated Origin Pulls or Cloudflare Tunnel); otherwise a client can skip Cloudflare.
- `KERVAN_ENV=production` is set, and the app has no `api.inspector(..)`.
- Migrations run as their own release step (`your-app migrate`), before the new version.
- TLS ends at the load balancer or reverse proxy; the app speaks plain HTTP behind it.
- `AppConfig.request_body_limit` (2 MiB) fits your largest request, no more.
- `AppConfig.shutdown_timeout` (30 s) is below the platform's kill timeout.
- Secrets come from the environment or a secret store, never from the repository.
- `RUST_LOG=kervan::cache=trace` is off: it logs cache key parts in clear.
- The docs UI is served only where you want the API to be public.
- The load balancer checks `GET /api/health/ready` (`api.health("/health")`); the liveness probe
  `GET /api/health/live`.
- CORS, compression and timeouts are tower layers on `api.layer(..)`.
