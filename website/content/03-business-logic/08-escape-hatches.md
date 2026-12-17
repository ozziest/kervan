+++
title = "Escape hatches"
description = "What to do when a built-in endpoint does not fit: a custom route, raw SQL, a tower layer, or your own axum router around Kervan."
+++

Kervan covers endpoints that read and write one table. Some endpoints are not like that: a
report, a webhook, a file. These are the ways out, from the smallest to the largest.

## 1. A hook

When a built-in endpoint almost fits, keep it and add a [hook](01-hooks-and-events.md). A hook is
a plain async function. It can read and write other tables with `ctx.db`, call services from
`ctx.state`, change the form, or stop the request with an error.

## 2. A custom route

When the endpoint is not a table operation, write it yourself. A
[custom route](07-custom-routes.md) is a path and your handler. It still runs behind Kervan's
middlewares, transaction and error format, and it appears in `kervan routes` and `--explain`.

```rust golden=src/routes.rs#health
```

Inside the handler you have the same tools as in a hook:

```rust
let mut query = SelectQuery::new(&posts::TABLE);
query.where_eq(posts::USER_ID, user_id)?;               // values converted to the column type
let rows: Vec<Record> = ctx.db.all(&query).await?;
let stored: Record = ctx.db.insert(&audit::TABLE, &Record::new().with(audit::ACTION, "signup")).await?;
```

## 3. Raw SQL

For what the query builder cannot say, such as joins, `GROUP BY` or window functions, use raw
SQL. The SQL text must be a `&'static str` written in your code; every value goes in the
parameters:

```rust
let rows: Vec<Record> = ctx.db.raw(
    "SELECT u.name, COUNT(p.id) AS posts FROM users u LEFT JOIN posts p ON p.user_id = u.id \
     WHERE u.age >= $1 GROUP BY u.id, u.name",
    [json!(18)],
).await?;
let changed: u64 = ctx.db.raw_execute("UPDATE users SET age = age + 1 WHERE id = $1", [json!(7)]).await?;
```

Parameters are `$1`, `$2` ... on every database. A write to a cached or searched table through
raw SQL is invisible to Kervan, so invalidate the cache and update the index yourself
([Caching](../04-running-in-production/01-caching.md), [Search](../02-core-concepts/08-search.md)).

## 4. A tower layer

For HTTP concerns that apply to every request, such as CORS, compression or timeouts, add a tower
layer with `api.layer(..)`. See [Extensions](../07-extensions/01-overview.md).

## 5. Your own axum router around Kervan

`app.router()` returns an ordinary `axum::Router` with every Kervan route and layer. Put it next
to routes Kervan does not know about, such as WebSockets or a static site, and serve the
combined router yourself:

```rust
let app = my_api::build(config, db, state)?;
let router = axum::Router::new()
    .route("/hello", axum::routing::get(hello)) // a route Kervan does not know about
    .merge(app.router());                       // every Kervan route, with its layers
let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
axum::serve(listener, router.into_make_service_with_connect_info::<std::net::SocketAddr>()).await?;
```

- Serve with `into_make_service_with_connect_info`, as above. Without it,
  `ctx.req.client_ip()` is empty and rate limits by IP cannot tell clients apart.
- `app.run()` also answers `cargo run -- kervan routes` and the other CLI commands. When you
  serve the router yourself, call `app.run()` for those, or keep a separate binary for them.
- Routes you add this way do not go through Kervan middlewares and are not in `kervan routes`,
  `--explain` or the OpenAPI document.

## Leaving Kervan

Your schema, migrations and data are ordinary PostgreSQL, MySQL or SQLite. Hooks are plain Rust
functions. Leaving Kervan means rewriting the endpoint statements as handlers, not moving data.
