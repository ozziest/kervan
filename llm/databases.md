# Databases and transactions

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

## Database URLs and TLS

- `sqlite://app.db`, `postgres://user:pw@host:5432/db`, `mysql://user:pw@host:3306/db` (feature `mysql`).
- TLS (rustls) is built in for PostgreSQL and MySQL. Say what you need in the URL:
  - `sslmode=require` (PostgreSQL) / `ssl-mode=required` (MySQL): encrypted, certificate not checked.
  - `sslmode=verify-full` / `ssl-mode=verify-identity`: encrypted, and the certificate must be
    valid for the host name. **Use this in production**; with `require` a server that is not
    yours could still answer.
  - A private CA: add `sslrootcert=/path/ca.pem` (PostgreSQL) / `ssl-ca=/path/ca.pem` (MySQL).
- Without an `sslmode`, PostgreSQL tries TLS and falls back to a plain connection
  (`prefer`). Over a network, always set it.
- The pool (`Database::connect`): sqlx limits (10 connections, 10 min idle, 30 min lifetime). A
  connection idle for at least `kervan::db::PING_AFTER_IDLE` (500 ms) is pinged before use and
  replaced if dead; one used more recently is not, so a database restart under load can fail one
  query per pooled connection. Other limits: build the pool with sqlx and pass
  `Database::from(pool)`. That pool pings on every acquire and skips the SQLite settings (create,
  WAL, foreign keys) and the MySQL session checks; for MySQL prefer `Database::connect`.

## MySQL and MariaDB (feature `mysql`)

```toml
kervan = { version = "..", features = ["mysql"] }       # kervan-cli: `cargo install kervan-cli --features mysql`
```

- `DATABASE_URL=mysql://user:pw@host:3306/db?ssl-mode=required` (`mariadb://` works too).
  MySQL 8.0+ and MariaDB 10.6+; an older server is refused at connect.
- TLS (rustls) is built in. MySQL 8's default login (`caching_sha2_password`) needs TLS: without
  it the connection fails. Use `ssl-mode=verify-identity` (or `verify-ca`) in production.
- Every connection pins `time_zone = '+00:00'` and a strict `sql_mode`, then checks them; a
  server that changes them is refused. Timestamps are stored and read as UTC.
- No `RETURNING`: insert, update, soft delete and upsert write and then read the row by its
  primary key, in one transaction (a short one of their own when the endpoint has no
  `.transaction()`). A primary key that is not AUTO_INCREMENT must be in the form (or set in a
  `before_insert` hook); otherwise the insert is a 500 that says so.
- Text compares by the column's collation (usually case-insensitive), in filters, `$like` and
  unique indexes.

## Transactions

`.transaction()` opens a transaction before the handler runs. Status < 400 commits; anything else
rolls back, including `ApiError`, `Halt::internal`, DB errors and panics. Without a transaction,
each statement is final on its own: a hook that fails after the INSERT does **not** undo it. When
a hook must be able to undo a write, use `.transaction()`. The bulk endpoints ([bulk.md](bulk.md)), `attach`
and `sync`, and an insert, update or patch with `.nested(..)` ([nested-writes.md](nested-writes.md)) are always one transaction.
