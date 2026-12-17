+++
title = "Installation"
description = "Install the kervan command from crates.io and create a project that compiles."
+++

Kervan is on crates.io in two crates: `kervan`, the library your project depends on, and
`kervan-cli`, which installs the `kervan` command.

## Requirements

- Stable Rust.

## Install the command

```shell
cargo install kervan-cli      # add --features mysql for MySQL / MariaDB
```

The crate is `kervan-cli`; the command it installs is `kervan`, in `~/.cargo/bin`. If your shell
says `command not found`, add `~/.cargo/bin` to your `PATH` (rustup does this by default). To
update later, run the same command again.

To add Kervan to a project you already have, instead of starting a new one:

```shell
cargo add kervan
```

## Create a project

```shell
kervan new my-api
```

`kervan new` writes a project skeleton that compiles, and refuses to write into a folder that is
not empty. The project depends on `kervan` from crates.io, at the same version as the command
(`kervan = "0.0.2"` in its `Cargo.toml`). Keep the two versions equal: after `cargo install
kervan-cli` installs a newer command, raise the version in `Cargo.toml` too. The command prints
the next steps:

```text title=terminal
created ./my-api

next:
  cd my-api
  cp .env.example .env
  # write your tables in migrations/0001_init.sql
  cargo run -- migrate
  kervan schema pull
  cargo run
```

Every new project also gets a copy of `LLM.md`, the guide that coding agents read.

## Keep LLM.md up to date

`LLM.md` describes one version of Kervan; its third line names it (`Kervan version: 0.0.2`). The
copy in your project does not change when you upgrade, and an agent that reads an old copy
writes code for the old API, or says a feature does not exist. After you raise `kervan` in
`Cargo.toml`, write the matching guide:

```shell
kervan llm
```

```text title=terminal
LLM.md updated: Kervan 0.0.2 → 0.0.3
```

- The guide ships inside the `kervan` crate. `kervan llm` copies the one of the version in
  `Cargo.lock` (found with `cargo metadata`), whatever the version of the command itself. It
  works offline once the crate is downloaded, and with a git or path dependency too.
- When the copy is already right it says `LLM.md is already the guide of Kervan 0.0.3` and writes
  nothing. Edits you made to `LLM.md` are overwritten: keep your own notes for agents in another
  file.
- Two places warn about an old copy, without failing: `kervan schema check` (so CI shows it), and
  `cargo run` when the server starts in a debug build:

  ```text title=terminal
  warning: LLM.md is the guide of Kervan 0.0.2, but this project uses Kervan 0.0.3. Run `kervan llm` to update it.
  ```

  A project without `LLM.md` gets no warning.
- Errors: the project does not depend on `kervan`; it builds with two `kervan` versions (keep
  one); or its `kervan` version is 0.0.2 or older, which ship no guide in the crate (upgrade
  `kervan`).

## Databases

SQLite and PostgreSQL work out of the box. MySQL 8.0+ and MariaDB 10.6+ need the `mysql`
feature, in your project's `Cargo.toml` and in the command (`--features mysql` above):

```toml title=Cargo.toml
kervan = { version = "0.0.2", features = ["mysql"] }
```

Ask for TLS in the URL of a database on another machine:
`postgres://..?sslmode=verify-full` or `mysql://..?ssl-mode=verify-identity`. MySQL 8's default
login does not work over a plain connection, and PostgreSQL without `sslmode` may fall back to
plain text. See [databases](../04-running-in-production/03-databases.md).

## Run it

```shell
cd my-api
cp .env.example .env
cargo run
```

The app reads `DATABASE_URL` and `APP_PORT` from `.env`. The default is SQLite
(`sqlite://app.db`) on port 3000. For PostgreSQL, set a `postgres://` URL instead.

## Your first table

Migrations are plain SQL files in `migrations/`. Write one, apply it, then generate the schema
code from the live database:

1. Write the table in `migrations/0001_init.sql` (later ones: `kervan migrate new <name>`), then
   apply it with `cargo run -- migrate`. `cargo run -- migrate status` lists what is applied;
   `cargo run -- migrate revert` undoes the last one if it has a `.down.sql`. See
   [migrations](../02-core-concepts/09-migrations.md).
2. Run `kervan schema pull`. It writes `src/schema/*.rs`. Review the diff and commit it.
3. Write `src/tables/<table>.rs` with a [resource](../02-core-concepts/01-resources-and-endpoints.md)
   and one statement per endpoint, then call it from `lib.rs`: `tables::users(&mut api);`.
4. Check the route with `cargo run -- kervan routes --explain "<METHOD> <path>"`.
5. Run `kervan schema check` in CI. It exits with 1 when the code and the database drift apart.

## Try the golden project

The golden project and the framework's tests live in the repository, not in the crates:

```shell
git clone https://github.com/ozziest/kervan && cd kervan
```

The repository contains `golden/`, a small blog API that uses every feature. It is the best
place to copy patterns from:

```shell
cd golden
export DATABASE_URL=sqlite://golden.db
cargo run -- migrate
cargo run
```

Then, from another terminal:

```shell
curl -X POST localhost:3000/api/users \
     -H 'content-type: application/json' \
     -d '{"email":"ada@example.com","name":"Ada"}'
curl localhost:3000/api/users
```

## Run the framework's tests

This is for working on Kervan itself; you need Docker for the PostgreSQL half. To make a test
project use your checkout instead of crates.io, create it with
`kervan new my-api --kervan-path /path/to/kervan/crates/kervan`.

Every integration test runs on SQLite and PostgreSQL, and on MySQL with
`KERVAN_TEST_MYSQL_URL` and `--features kervan/mysql,golden/mysql`. Docker starts PostgreSQL on port 55432:

```shell
docker compose up -d
cargo test --workspace
```

Without Docker, `KERVAN_SKIP_POSTGRES=1 cargo test --workspace` runs the SQLite tests only.
