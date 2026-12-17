<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/kervan-logo-dark.svg">
  <img src="brand/kervan-logo-light.svg" alt="Kervan" height="56">
</picture>

# Kervan

**REST APIs you can read, review and trust.** Kervan turns your database tables into REST
endpoints in Rust, and every one of those endpoints is written out in code.

> ⚠️ **Kervan is not production-ready.** It is an early MVP. See [Project status](#project-status)
> before you build anything real on it.

---

Frameworks that do a lot for you also hide a lot from you. With hidden conventions, magic folders
and runtime reflection, the code you read is not the code that runs. That hurts most at code
review, and more so now that AI agents write much of the code.

Kervan does not hide anything. You declare what each endpoint does, and the Rust compiler and Kervan's
startup checks reject what does not make sense. Any route can tell you, step by step, what it
does.

## Five endpoints, one statement each

```rust
pub fn users(api: &mut Api) {
    let users = api.resource("users", &TABLE);

    users
        .insert()
        .transaction()
        .fillable([EMAIL, NAME, AGE])
        .validation(validation())
        .timestamps(CREATED_AT, UPDATED_AT)
        .before_insert(email_must_be_unique)
        .after_commit_event(send_welcome_email);

    users.paginate(PAGINATE_DEFAULTS);
    users.show();
    users.update().fillable([NAME, AGE]).touch(UPDATED_AT);
    users.delete();
}
```

This gives you `POST`, `GET` (paginated), `GET /{id}`, `PUT /{id}` and `DELETE /{id}` on
`/api/users`. Each endpoint has mass-assignment protection, validation, type-checked input,
timestamps and a transaction. The welcome email goes out only after the row is committed.

The declaration describes the API, and hooks hold the business rules. A hook is a plain async
function:

```rust
pub async fn email_must_be_unique(ctx: BeforeInsert) -> HookResult<BeforeInsert> {
    let mut query = SelectQuery::new(&users::TABLE);
    query.where_eq(users::EMAIL, ctx.form.require_str(users::EMAIL)?)?;
    if ctx.db.exists(&query).await? {
        return Err(ApiError::bad_request("user.email_taken", "The email is already in use.").into());
    }
    Ok(ctx)
}
```

## Ask any route what it does

```
$ cargo run -- kervan routes --explain "POST /api/users"

POST /api/users  users · insert → kervan::handlers::insert
  table        users (pk: id, bigint)
  transaction  yes
  steps
     1  ▸ middleware golden::middlewares::limit_signups
     2  transaction.open
     3  form.fillable           name, age, email
     4  form.validate           name: required, min(2), max(50) · age: integer, between(13, 130) · email: required, email, max(255) · column types
     5  form.timestamps         created_at, updated_at
     6  ▸ before_insert golden::tables::users::normalize_email
     7  ▸ before_insert golden::tables::users::email_must_be_unique
     8  action.insert           INSERT .. RETURNING *
     9  transaction.commit
    10  ▸ after_commit event golden::tables::users::send_welcome_email
```

A test checks, on every endpoint type, that the steps it prints are exactly the steps a real
request runs.

## Why Kervan

- **Explicit.**
  - A route exists only if a line of your code adds it.
  - Table names are never pluralized or re-cased.
  - Query features stay closed until you open them.
- **Mistakes fail early.**
  - A typo in a column name does not compile.
  - Neither does a hook attached to the wrong step, nor a service missing from your app state.
  - Configuration mistakes stop the app at startup and are all listed at once.
- **Your data stays correct.**
  - Each client value is converted to its column's type before any SQL runs.
  - SQL is built only from generated schema constants.
  - A panic returns a 500 and rolls the transaction back.
  - Kervan returns an error instead of guessing, for example when the database no longer matches
    the generated schema.
- **Side effects are honest.**
  - Hooks are awaited and can stop the request.
  - Events run alongside the request.
  - `after_commit_event` runs only after a successful commit.
- **Made for AI-assisted teams.**
  - Every feature has one way to be written.
  - [`LLM.md`](LLM.md) and [`llm/`](llm) give coding agents the whole API, one file per
    feature, and list what does not exist so they do not invent it. The guide ships inside the
    `kervan` crate; a project's `LLM.md` points agents to the copy of the version in `Cargo.lock`.
- **No macros in your code.** Plain Rust functions and values. The only generated code is your
  schema, from `kervan schema pull`, and it is committed and reviewable.

## Project status

Kervan is **not ready for production**. In plain terms:

- **Features are missing.** No OAuth / social sign-in, two-factor codes or passkeys yet. The
  search sync queue lives in memory: after a crash, `kervan search reindex` repairs the index.
- **The API will change.** Names and signatures may break between versions with no migration path.
- **It is a 0.0.x release** on crates.io (`kervan`, `kervan-cli`). The JS client is not on npm
  yet. It has had no security audit or performance benchmarks.
- **It runs on SQLite, PostgreSQL, MySQL 8.0+ and MariaDB 10.6+** (MySQL and MariaDB behind the
  `mysql` feature).

The core is tested: every integration test runs against SQLite and PostgreSQL, and against MySQL
and MariaDB when `KERVAN_TEST_MYSQL_URL` is set. Use Kervan to
explore, prototype and give feedback, but don't run anything important on it yet.

## Quick start

To start a project of your own, follow [Installation](https://usekervan.com/docs/getting-started/installation/).
To work on Kervan itself, you need stable Rust and Docker; Docker runs PostgreSQL for the tests.

```bash
git clone https://github.com/ozziest/kervan && cd kervan
docker compose up -d                 # PostgreSQL (TLS on) on port 55432
cargo test --workspace               # runs every test on SQLite and PostgreSQL

cd golden                            # the reference project: a small blog API
export DATABASE_URL=sqlite://golden.db
cargo run -- migrate
cargo run                            # http://localhost:3000 (APP_PORT to change)
```

```bash
curl -X POST localhost:3000/api/users \
     -H 'content-type: application/json' \
     -d '{"email":"ada@example.com","name":"Ada"}'
curl localhost:3000/api/users
```

No Docker? `KERVAN_SKIP_POSTGRES=1 cargo test --workspace` runs the SQLite half.

MySQL or MariaDB too (any server you can reach; every test makes its own database and drops it):

```bash
KERVAN_TEST_MYSQL_URL="mysql://root:pw@127.0.0.1:3306/kervan?ssl-mode=required" \
  cargo test --workspace --features golden/mysql
```

## How you work with Kervan

1. Write a migration in plain SQL (`kervan migrate new <name>`) and apply it with
   `cargo run -- migrate`. An app for several databases keeps one folder per database; `llm/schema.md`
   lists the DDL of every type on each, checked by a test.
2. Run `kervan schema pull` to generate `src/schema/*.rs` from the database, then review the diff.
3. Declare resources and endpoints, and put business rules in hooks.
4. Run `cargo run -- kervan routes --explain "<METHOD> <path>"` to check a route's flow. While
   developing, `/_inspector` shows what each request did (steps, SQL, logs, errors), and
   `cargo run -- kervan inspect last-error` prints the last failure as text for you or your LLM.
5. Run `kervan schema check` in CI; it fails when the code and the database drift apart.

## Repository

| Path | What it is |
|---|---|
| [`crates/kervan`](crates/kervan) | The framework |
| [`crates/kervan-cli`](crates/kervan-cli) | The `kervan` command: `new`, `llm`, `schema pull`, `schema check`, `migrate new`, `relations suggest` |
| [`golden`](golden) | The reference project. Copy patterns from here. |
| [`kervan-client`](kervan-client) | The JavaScript and TypeScript client, typed by its `generate` command from the OpenAPI document |
| [`website`](website) | The documentation website: Markdown pages, theme and settings |
| [`crates/kervan-docs`](crates/kervan-docs) | Builds the website: `cargo run -p kervan-docs` (or `-- serve`) |
| [`LLM.md`](LLM.md), [`llm`](llm) | The usage guide for AI coding agents, readable by humans: `LLM.md` holds the rules and an index, `llm/` one file per feature |

## Background

Kervan grows out of [Axe API](https://github.com/axe-api/axe-api), a Node.js framework by the same
author. It keeps the core idea of turning a database schema into a REST API with very little code.
It drops the magic: auto-discovery, naming conventions and implicit behavior.

## License

[MIT](LICENSE)
