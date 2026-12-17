+++
title = "Databases"
description = "SQLite, PostgreSQL and MySQL: connection URLs, TLS, and what differs between them."
+++

Kervan runs the same endpoints on SQLite, PostgreSQL and MySQL or MariaDB. The URL picks the
backend:

```rust
let db = Database::connect(&kervan::env::required("DATABASE_URL")?).await?;
```

| Backend | URL |
|---|---|
| SQLite | `sqlite://app.db` |
| PostgreSQL | `postgres://user:pw@host:5432/db?sslmode=verify-full` |
| MySQL, MariaDB | `mysql://user:pw@host:3306/db?ssl-mode=verify-identity` (cargo feature `mysql`) |

## One app, several databases

An app that people install on the database they already run keeps one migrations folder per
database. [Migrations](../02-core-concepts/09-migrations.md#one-app-several-databases) lists the
DDL of every column type on each database, tested on all three, and how to translate a migration
with an AI assistant.

## TLS

TLS is built in (rustls) for PostgreSQL and MySQL. The URL says what you need:

| PostgreSQL | MySQL | Meaning |
|---|---|---|
| `sslmode=require` | `ssl-mode=required` | encrypted, the certificate is not checked |
| `sslmode=verify-full` | `ssl-mode=verify-identity` | encrypted, and the certificate must be valid for the host |
| `sslrootcert=/path/ca.pem` | `ssl-ca=/path/ca.pem` | trust a private CA |

Use `verify-full` / `verify-identity` in production. With `require`, a server that is not yours
could still answer.

Without an `sslmode`, PostgreSQL tries TLS and falls back to a plain connection. Over a network,
always set it.

## The connection pool

`Database::connect` opens a pool with sqlx's limits: at most 10 connections, an idle connection is
closed after 10 minutes, and every connection is replaced after 30 minutes.

A connection can die while it waits in the pool: the database restarts, or a proxy such as
PgBouncer or a firewall closes it. To catch that, the pool checks a connection before handing it
out, with a ping: one round trip to the database.

- A connection used in the last 500 ms (`kervan::db::PING_AFTER_IDLE`) is not pinged. Under load
  that is almost every request, so requests do not wait for an extra round trip.
- A connection idle for longer is pinged. If the ping fails, the pool drops the connection and
  hands out another one. The request never sees the error.

One case is left. If the database restarts while the app is busy, a connection used less than
500 ms earlier is not pinged, and the query on it fails with a 500. The pool then drops that
connection, so each dead connection fails at most one request: up to 10 with the default pool.

### Your own pool

For other limits, build the pool with sqlx and pass it in:

```rust
use sqlx::postgres::PgPoolOptions;

let pool = PgPoolOptions::new()
    .max_connections(50)
    .connect(&kervan::env::required("DATABASE_URL")?)
    .await?;
let db = Database::from(pool);
```

A pool you build yourself has sqlx's defaults, not Kervan's: it pings on every acquire. It also
skips what `Database::connect` sets for you:

- SQLite: create the file if missing, WAL mode and foreign keys.
- MySQL: the session `time_zone` and `sql_mode`, and the server version check. Prefer
  `Database::connect` for MySQL.

## SQLite

Good for development, tests and small apps.

- `$iLike` filters are not available (`KERVAN-E014`).
- `NUMERIC` columns are refused: SQLite would lose precision. Store them as `TEXT`.
- `$like` is case-insensitive for ASCII letters.

## PostgreSQL

- Use `TIMESTAMPTZ` for timestamps; the schema pull refuses `timestamp`.
- Enum columns use `CREATE TYPE .. AS ENUM`. After changing the type, pull the schema again.
- `$like` is case-sensitive; `$iLike` is `ILIKE`.

## MySQL and MariaDB

```toml
kervan = { version = "..", features = ["mysql"] }
```

- MySQL 8.0+ and MariaDB 10.6+. An older server is refused at connect.
- MySQL 8's default login (`caching_sha2_password`) needs TLS: without it the connection fails.
- Every connection pins `time_zone = '+00:00'` and a strict `sql_mode`, then checks them. Times
  are stored and read as UTC.
- There is no `RETURNING`: writes read the row back by its primary key, in a transaction. A primary
  key that is not `AUTO_INCREMENT` must be in the form or set in a `before_insert` hook.
- Text compares by the column's collation, usually case-insensitive, in filters, `$like` and
  unique indexes.
- Use `DATETIME(6)`, not `DATETIME`, or microseconds are rounded away.
- The schema pull refuses `BIGINT UNSIGNED`, `YEAR` and `SET`.

## Raw SQL on every backend

Raw SQL in hooks binds parameters as `$1`, `$2` on every backend; Kervan turns them into `?` for
MySQL. The SQL is a `&'static str`: never build it with `format!`.
