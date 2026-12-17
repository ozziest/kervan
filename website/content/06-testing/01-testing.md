+++
title = "Testing"
description = "Unit tests for hooks without HTTP or a database, and HTTP tests of the real app on every backend."
+++

Hooks and middlewares are plain functions, so most of your logic is tested with plain unit tests.
For the rest, a test client calls the app you serve, in the same process, without a port.

## A hook

Every context type has a `test(..)` constructor. The test sits next to the hook:

```rust golden=src/tables/users.rs#hook_unit_test
```

The arguments after `(state, endpoint, ..)` are the slot's fields in order:

| Constructor | Arguments after `(state, endpoint, ..)` |
|---|---|
| `RequestCtx::test` | `(state, Option<EndpointInfo>)`; no `endpoint` argument |
| `BeforeInsert::test` / `AfterInsert::test` | `form` / `form, item` |
| `ListQuery::test` | `query` |
| `PageResult::test` / `AllResult::test` | `result` |
| `ShowQuery::test` / `ShowResult::test` | `query` / `item` |
| `ItemQuery::test` / `FoundItem::test` | `query` / `query, item` |
| `BeforeUpdate::test` / `AfterUpdate::test` | `item, form` |
| `BeforeDelete::test` / `AfterDelete::test` | `item` |

The database connects only if a query runs. To test headers or path parameters, replace the
request:

```rust
ctx.req = Request::test()
    .with_header("authorization", "Bearer x")
    .with_param("user_id", "7");
```

## The whole app

Your `lib.rs` has a `build(..)` function that `main` calls. Tests call the same function, so they
test exactly the app you serve:

```rust
let app = my_api::build(AppConfig::default(), db, state)?;
let client = app.test_client();                       // in-process, no port

let r = client.post("/api/users", json!({ "email": "a@b.co", "name": "Ada" })).await;
assert_eq!(r.status, 201);                            // also r.body, r.text, r.headers

let admin = client.with_header("authorization", "Bearer test-token");
assert_eq!(admin.delete("/api/users/1").await.status, 204);
```

The client has `get`, `post`, `put`, `patch`, `delete`, `delete_json` (a `DELETE` with a JSON
body, for [`bulk_delete`](../02-core-concepts/11-bulk-operations.md)) and `send_form` for form
bodies. A test from the golden project:

```rust golden=tests/integration/posts.rs#test_soft_delete
```

For [MCP](../05-api-and-clients/04-mcp.md) endpoints, `client.mcp_call("/api/mcp/reader",
"get_api_tags_id", json!({ "id": 1 }))` calls a tool and `client.mcp_request(path, "tools/list",
json!({}))` sends any method. The answer is in `r.body["result"]`, a protocol error in
`r.body["error"]`.

## Every backend

SQL differs between databases, so run every HTTP test on each one you support. The golden
project's `each_backend` runs a test on SQLite, then on PostgreSQL in a fresh schema, then on
MySQL when the `mysql` feature and `KERVAN_TEST_MYSQL_URL` are set. Copy
`golden/tests/integration/common/mod.rs` to start.

- `KERVAN_TEST_POSTGRES_URL` points at the test PostgreSQL.
- `KERVAN_SKIP_POSTGRES=1` skips it, and says so loudly.

Keep every integration test in one test binary: `tests/integration/main.rs` declares each file as
a module (`mod users;`). Each top-level `tests/*.rs` file links the whole app again, which costs
build time and disk.

## Events and search

- Events run on their own tasks and nothing waits for them, so poll for their effects instead of
  checking once.
- Give the app a `MemoryEngine` for search. `api.search_engine_shared(engine.clone())` keeps a
  handle to inspect it. Call `app.search_settled().await` after writes, before searching: sync
  runs in the background.

## What a request did

With `AppConfig { steps_header: true, .. }`, each response carries `x-kervan-steps`: every step
the request ran, in order. `r.steps()` reads it in a test. The same steps, for a route rather
than a request, come from:

```bash
cargo run -- kervan routes --explain "POST /api/users"
```

Turn the header off in production: it shows your hooks' names.
