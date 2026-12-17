+++
title = "Migrations"
description = "Plain SQL files, applied by the app: writing, applying and reverting them, and writing one migration for PostgreSQL, MySQL and SQLite."
+++

A migration is a plain SQL file. Kervan has no schema builder: you write the SQL your database
runs, and `kervan schema pull` turns the result into Rust code. Nothing is generated from Rust,
and nothing is hidden: the file is the change.

## The workflow

1. Write the change in a new file: `kervan migrate new add_tags` creates the next one, empty.
2. Apply it: `cargo run -- migrate`.
3. Generate the schema code: `kervan schema pull`. Review the diff of `src/schema/` and commit
   it with the migration.

```bash
kervan migrate new add_tags          # migrations/0002_add_tags.sql
cargo run -- migrate                 # applied   0002_add_tags
cargo run -- migrate status          # applied   0001_init
                                     # applied   0002_add_tags
cargo run -- migrate revert          # reverted  0002_add_tags (needs a .down.sql)
kervan schema pull
```

The app applies migrations, not the `kervan` command: in production you run the same binary
with the `migrate` argument before the new version starts (see
[deployment](../04-running-in-production/04-deployment.md)). A new project has this in
`main.rs`:

```rust
kervan::cli::run(db, "migrations", |db| my_api::build(config, db, state)).await
```

`migrate [status | revert]` runs before the app is built, so a migration that adds what the
app's startup checks expect comes first. With no argument the binary serves; `help` lists the
other commands, and an unknown one is an error rather than a server.

## Files

| File | Meaning |
|---|---|
| `0002_add_tags.sql` | a change that is not reverted |
| `0002_add_tags.up.sql` and `0002_add_tags.down.sql` | a change and its undo (`kervan migrate new add_tags --reversible`) |

- Files run in the order of their number. Each runs once; the applied ones are recorded in the
  `_sqlx_migrations` table (`kervan schema pull` skips it).
- **Never edit an applied file.** Its checksum is recorded, and `migrate` refuses to run when it
  changed: "never edit an applied migration; put the change in a new one". Fix a mistake with a
  new migration.
- `migrate revert` undoes only the last applied migration, and only with its `.down.sql`.
  Without one it refuses and changes nothing.
- On PostgreSQL and SQLite each file runs in a transaction: a file that fails leaves no trace.
  MySQL commits every `CREATE`, `ALTER` and `DROP` at once, so a file that fails halfway stays
  half applied. Keep one change per file on MySQL. The error says what to do.

Under the hood this is [sqlx's migrator](https://docs.rs/sqlx/latest/sqlx/migrate/struct.Migrator.html),
so a project that already uses `sqlx migrate` keeps its files and its table.

## Column types

Write exactly this DDL for each type. Every row is applied to all three databases and read back
by a test, so these are known to work. The first column is what `kervan schema pull` writes.

| ColumnType | PostgreSQL | MySQL / MariaDB | SQLite |
|---|---|---|---|
| `BigInt`, primary key | `BIGSERIAL PRIMARY KEY` | `BIGINT AUTO_INCREMENT PRIMARY KEY` | `INTEGER PRIMARY KEY AUTOINCREMENT` |
| `Integer` | `INTEGER` | `INT` | `INT` |
| `BigInt` | `BIGINT` | `BIGINT` | `BIGINT` |
| `Real` | `DOUBLE PRECISION` | `DOUBLE` | `REAL` |
| `Boolean` | `BOOLEAN` | `BOOLEAN` | `BOOLEAN` |
| `Text` | `TEXT` | `TEXT` | `TEXT` |
| `Varchar(255)` | `VARCHAR(255)` | `VARCHAR(255)` | `VARCHAR(255)` |
| `Timestamp` | `TIMESTAMPTZ` | `DATETIME(6)` | `TIMESTAMP` |
| `Date` | `DATE` | `DATE` | `DATE` |
| `Time` | `TIME` | `TIME(6)` | `TIME` |
| `Uuid` | `UUID` | `CHAR(36)` | `UUID` |
| `Numeric` | `NUMERIC(12,2)` | `DECIMAL(12,2)` | `TEXT` |
| `Json` | `JSONB` | `JSON` | `JSON` |
| `Blob` | `BYTEA` | `BLOB` | `BLOB` |

- SQLite: `INTEGER` is a `BigInt` and `INT` an `Integer`. Never `INTEGER` for a 32-bit column,
  never `INT` for the primary key (`AUTOINCREMENT` needs `INTEGER PRIMARY KEY`).
- `kervan schema pull` refuses, and names the column: `timestamp` without time zone and `timetz`
  on PostgreSQL; `YEAR`, `SET` and `BIGINT UNSIGNED` on MySQL; `DECIMAL` or `NUMERIC` on SQLite.
- It reads these, but do not use them: `SERIAL` (a 32-bit key), `DATETIME` without `(6)` (loses
  microseconds), `FLOAT` for money.

Enums: PostgreSQL `CREATE TYPE mood AS ENUM ('happy', 'sad');` and then a `mood` column;
MySQL `mood ENUM('happy', 'sad')`; SQLite `mood TEXT CHECK (mood IN ('happy', 'sad'))`.

## Keys, indexes and constraints

- `NOT NULL`, `DEFAULT`, `UNIQUE` and `CHECK (..)` are written the same everywhere. A boolean
  default is `DEFAULT FALSE` or `DEFAULT TRUE`.
- Write foreign keys at the table level: `FOREIGN KEY (user_id) REFERENCES users (id)`. MySQL
  before 9.0 accepts `user_id BIGINT REFERENCES users (id)` in the column and creates no
  foreign key, without an error.
- `CREATE INDEX posts_user_id ON posts (user_id);` works everywhere. Index names must be unique
  in the whole database on PostgreSQL and SQLite.
- Lowercase `snake_case` names, never a reserved word (`order`, `user`, `group`, `key`,
  `rank`, `before`...).

## Changing a table

- Adding a nullable column, renaming a column or a table, and dropping a column are plain
  `ALTER TABLE` statements on every database.
- Adding a `NOT NULL` column: always write a `DEFAULT`. Without one, PostgreSQL and SQLite refuse
  it on a table with rows, and MySQL silently fills `0` or `''`.
- On SQLite, anything else (a type, `NOT NULL`, a default or a constraint changes, a foreign key
  is added) needs a new table: create it, copy the rows, drop the old table, rename the new one,
  and create its indexes again. SQLite's documentation lists the steps in
  [Making Other Kinds Of Table Schema Changes](https://www.sqlite.org/lang_altertable.html#otheralter).

## One app, several databases

An app that people install on the database they already run keeps one folder per database, with
the same file names, and says so in `kervan.toml`:

```toml
[migrations]
dirs = ["migrations/postgres", "migrations/mysql", "migrations/sqlite"]
```

`kervan migrate new` then writes the next file in each folder. The app picks the folder from the
connection, as the golden project does:

```rust
let backend = match db.backend() {
    Backend::Sqlite => "sqlite",
    Backend::Postgres => "postgres",
    _ => "mysql",
};
Migrations::new(format!("migrations/{backend}"))
```

Write the migration for one database, then translate it with the rules on this page, by hand or
with an AI assistant. The guide for agents holds the same rules, written for assistants, in
`llm/schema.md` ([Guide for coding agents](../01-getting-started/05-guide-for-agents.md)). A prompt that works:

> Translate `migrations/postgres/0004_x.sql` to MySQL and SQLite for a Kervan app. Follow
> llm/schema.md of the Kervan guide exactly: use only the DDL in its column table, table-level foreign keys,
> and its rules for changing a table.

Generate `src/schema` from **one** database, PostgreSQL if you support it. Three things have no
exact twin: MySQL has no UUID type (`CHAR(36)` reads as `Varchar(36)`), SQLite has no decimal
type (`TEXT` reads as `Text`) and reads an enum's `CHECK` as `Text`, and only PostgreSQL gives
enum types a name. The schema pulled from PostgreSQL runs on all three: a test writes, reads and
filters every type with it on each database. On SQLite a decimal stored as `TEXT` cannot use
`<`, `>` or `between` filters (`KERVAN-E015`).
