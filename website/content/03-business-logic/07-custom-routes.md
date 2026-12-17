+++
title = "Custom routes"
description = "An endpoint that is not one of the built-in types: your handler, behind Kervan's middlewares and transaction."
+++

Some endpoints are not a list, a show or a write of one table: a health check, a login, a report.
A custom route is a path plus your own handler.

```rust golden=src/routes.rs#health
```

## Declaring one

```rust
api.route(route::get("/health")).handler(check);                              // /api/health
api.route(route::post("/login")).middleware(rate_limit).handler(login);       // /api/login
users.route(route::get("/stats")).handler(stats);                             // /api/users/stats
users.route(route::post("/{id}/activate")).transaction().handler(activate);
```

`route::get`, `post`, `put`, `patch` and `delete` live in the `route` module, because a resource
already has `delete()` and `patch()` endpoint methods. A route statement without `.handler(..)`
stops the build (`KERVAN-E035`).

The path starts with `/` and can have `{param}` segments, read with `ctx.req.param("id")`. A fixed
segment wins over a parameter, so `/stats` and `/{id}` coexist. A real conflict is `KERVAN-E030`.

## A route on the resource path itself

A resource route's path is added after the resource path, so `"/stats"` on `users` is
`/api/users/stats`. The path `"/"` is the resource path itself, with no trailing slash:

```rust
let media = api.resource("media", &media_assets::TABLE);
media.list();
media.route(route::post("/")).handler(upload);                                // POST /api/media
```

Use it when the resource's own path needs your handler, for example an upload that arrives as
multipart instead of JSON. The route keeps the resource's middlewares, so login and membership
checks you put on the resource still run.

Edge cases:

- `.insert()` also serves `POST /api/media`. Both on one resource stop the build (`KERVAN-E030`).
  Pick one.
- `route::post("")` stops the build (`KERVAN-E003`): a path always starts with `/`.
- `POST /api/media/` (with the trailing slash) is a `404`, as for every Kervan route.

## The handler

```rust
pub async fn stats(ctx: RequestCtx) -> Result<Response, Halt> {
    let total = ctx.db.count(&SelectQuery::new(&users::TABLE)).await?;
    Ok(Response::ok(json!({ "total": total })))
}
```

It gets the same context as a middleware. `ctx.endpoint` is `Some(..)` on a resource's route and
`None` on an app route.

## What runs, and what does not

Kervan's wrapper runs as for any endpoint:

- Middlewares first: the resource's, then the route's.
- `.transaction()` commits below `400` and rolls back otherwise.
- A panic becomes a `500`.
- `--explain` shows `▸ handler <path::to::fn>`.

Nothing of a built-in endpoint runs inside your handler: no parent check, soft delete filter,
validation, cache or view. Call what you need yourself, such as `ctx.db` queries or
`kervan::form::validate`. Raw SQL also skips what Kervan adds to its own queries.

## Permissions

A custom route runs no policy by itself. Call the table's
[policy](10-actor-and-policies.md#endpoints-without-a-policy) with `policy().check(..)` before
the write, so the route keeps the same rules as the built-in endpoints. Often the change fits a
`PATCH` on the table instead, which runs the policy without any code.

## Documenting it

Kervan cannot see what a handler sends, so a route is listed as `Custom endpoint (<handler>)`
until you describe it with `.doc(RouteDocument::new(..))`, as the health route above does. See
[OpenAPI and docs UI](../05-api-and-clients/01-openapi-and-docs-ui.md).
