+++
title = "Status"
description = "What works today, what is missing, and what will change before 0.1."
+++

Kervan is an early MVP. Read this page before you build anything real on it.

| | |
|---|---|
| Production-ready | Not yet |
| Version | 0.0.7 |
| API stability | Changes until 0.1, without deprecation periods |
| crates.io | [`kervan`](https://crates.io/crates/kervan), [`kervan-cli`](https://crates.io/crates/kervan-cli) |
| npm | `kervan-client` not published |
| Security audit | None yet |
| Maintainers | One |
| Tested on | SQLite, PostgreSQL, MySQL and MariaDB: every integration test runs on each |

## What works

- **Endpoints:** insert, paginate, list all, show, update, patch, delete, force delete, upsert,
  search and [bulk insert, patch, delete and force delete](../02-core-concepts/11-bulk-operations.md) (all or
  none), nested under a parent with `.under(..)`, and custom routes.
- **Queries:** filters, sorting, field selection and includes, each opened per endpoint.
- **Writes:** fillable fields, validation, timestamps, reference checks, transactions, [nested writes](../02-core-concepts/12-nested-writes.md) on insert, update and patch
  (server keys, positions, row hooks, your own body shape; one level deep).
- **Business logic:** hooks before and after each step, events after the commit.
- **Auth:** password sign-in, sessions in a cookie, bearer tokens, JWT, refresh tokens with reuse
  detection, password reset, email verification, API keys.
- **Data:** views that hide or add fields, soft delete, row scopes (who sees which rows of a
  table).
- **Production:** caching (in memory or Redis) with scopes, rate limits, full-text search (in
  memory or OpenSearch), connection pool, TLS to the database.
- **Clients:** an OpenAPI 3.1 document and a docs UI, error codes on every error, languages
  through a translation hook.
- **Tooling:** `kervan new`, `kervan schema pull` and `schema check`, `kervan routes --explain`,
  and an [inspector](../06-testing/02-inspector.md) for development.

## What is missing

- **More sign-in methods.** Password sign-in, sessions, tokens, JWT and API keys are built in
  ([Authentication](../03-business-logic/05-authentication.md)). OAuth / social sign-in,
  two-factor codes and passkeys are not.
- **A durable search queue.** Index updates run after the commit in the same process. If the
  process stops, or the search engine is down for long, changes can be lost; run
  `kervan search reindex` to repair.
- **Other protocols.** No GraphQL, WebSockets or server-sent events. You can serve them next to
  Kervan ([Escape hatches](../03-business-logic/08-escape-hatches.md)).
- **Search engines other than OpenSearch** built in. Implement `SearchEngine` for another one.

## Until 0.1

The goal of 0.1 is a stable API for what already exists, not more features:

- Names and signatures may still change. Each change updates the guide for agents (`LLM.md`, `llm/`), the golden project and
  these pages in the same commit, so they never disagree with the code.
- Every startup check keeps its `KERVAN-E` code, and every error keeps its `code`.
- New features wait until after 0.1, unless they fix a security problem.

## Feedback

Bugs, questions and reports of anything on this site that is wrong or out of date are welcome as
issues on GitHub.
