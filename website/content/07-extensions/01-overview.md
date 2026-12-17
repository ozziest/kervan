+++
title = "Extensions"
description = "CORS, security headers, compression and the rest: ready-made tower layers, added with one line each."
+++

Kervan has no plugin system of its own. It runs on axum, so every
[tower](https://docs.rs/tower) layer works with it: CORS, compression, timeouts, request ids,
access logs. Most come from the [`tower-http`](https://docs.rs/tower-http) crate. You add the
crate and write one `api.layer(..)` line each.

```sh
cargo add tower-http --features cors,compression-gzip,compression-br,timeout,request-id,set-header,trace
```

The golden project keeps every layer in one function, called from `build`:

```rust golden=src/layers.rs#layers
```

## Node packages and what to use instead

| In Node (Express, Fastify) | In Kervan | Page |
|---|---|---|
| `cors`, `@fastify/cors` | `tower_http::cors::CorsLayer` | [CORS](02-cors.md) |
| `helmet`, `@fastify/helmet` | `tower_http::set_header::SetResponseHeaderLayer` | [Security headers](03-security-headers.md) |
| `compression`, `@fastify/compress` | `tower_http::compression::CompressionLayer` | [Compression](04-compression.md) |
| `connect-timeout` | `tower_http::timeout::TimeoutLayer` | [Timeouts, request ids and logs](05-timeouts-request-ids-and-logs.md) |
| `express-request-id`, `morgan`, `pino-http` | `tower_http::request_id`, `tower_http::trace::TraceLayer` | [Timeouts, request ids and logs](05-timeouts-request-ids-and-logs.md) |
| `multer`, `@fastify/multipart` | built in: `ctx.req.file(..)` | [File uploads](06-file-uploads.md) |
| `body-parser` | built in: JSON, form and multipart bodies | [Validation](../03-business-logic/02-validation.md) |
| `express-rate-limit`, `@fastify/rate-limit` | built in: `RateLimit` | [Rate limits](../04-running-in-production/02-rate-limits.md) |
| `passport`, `@fastify/jwt` | built in: `api.auth(..)` | [Authentication](../03-business-logic/05-authentication.md) |

## A layer or a middleware?

Both run before your endpoint, but they see different things.

- **A layer** sees the raw HTTP request and response, for every URL, including 404s and the
  docs UI. It knows nothing about tables, `ctx.state` or the database. Use a layer for HTTP
  concerns: headers, encodings, timeouts, logs.
- **A Kervan middleware** runs on the endpoints you attach it to. It gets `ctx.state`,
  `ctx.db` and the route, and it appears in `--explain` and in the OpenAPI document. Use a
  middleware when you decide who may call an endpoint.

## Order

Each `api.layer(..)` wraps everything added before it. A request meets the **last** line first,
and its response passes the **first** line last. In the function above, a new request gets its
id first, so the access log and every later step can use it. CORS answers a browser's preflight
before the timeout or the endpoint run.

## Writing your own

A "plugin" in Kervan is a plain function that takes `&mut Api` and adds what it needs: layers,
routes, resources. `layers::http(&mut api)` above is one. Nothing is registered by name and
nothing runs that `build` does not call, so the list of calls in `build` is the whole app.
