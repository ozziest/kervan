+++
title = "Inspector"
description = "See what each request did while you develop: its steps, its SQL, its logs and its error, in a browser panel or as text for an LLM."
+++

The inspector records every request of the running app in memory: the request and the
response, the handler steps, each SQL statement with its duration, the log lines and the error.
You read it in a panel at `/_inspector`, or as text in the terminal.

It is a development tool. It cannot run in production.

## Turn it on

The golden app turns it on in debug builds only:

```rust golden=src/lib.rs#inspector
```

At start the app prints where the panel is:

```text
Kervan listens on http://localhost:3000
Inspector: http://localhost:3000/_inspector
```

The settings, all optional:

```rust
api.inspector(
    Inspector::new()
        .capacity(1000)                          // entries kept (default 500); the oldest goes first
        .mask_fields(["iban"])                   // more names to mask
        .slow_query(Duration::from_millis(50)),  // the slow query warning (default 100 ms)
);
```

## Never in production

`api.build()` refuses the inspector in a release build (`cargo build --release`) and when
`KERVAN_ENV=production` is set (`KERVAN-E061`). There is no setting that allows it. Keep the
`cfg!(debug_assertions)` check above, so a release build never calls it.

## The panel

![The inspector panel: the list of requests on the left; on the right a failed request with its error and its SQL tab, where the failed statement is marked](screenshots/inspector.png)

Open `/_inspector` in the browser. On the left is the list of requests: time, method, path,
status, duration and number of SQL statements. New requests appear as they finish. You can
filter by status class, by path, and show only errors or only requests with warnings.

Select a request to see its tabs. The address keeps your choice: `/_inspector#12/sql` opens
request 12 on its SQL tab, so you can share it with a teammate on the same machine.

| Tab | What it shows |
|---|---|
| Request | headers, query parameters, body |
| Response | headers, body |
| Steps | the handler steps that ran (the same list as `x-kervan-steps`) |
| SQL | each SQL statement with its duration; a failed one is marked |
| Logs | the info, warn and error log lines of the request |

The error code, its message and the detail of an internal error sit above the tabs, with the
warnings. **Copy for LLM** copies the request as text (see below).

A request also gets a warning for a query that took `slow_query` or longer, and for the same SQL
run 5 times or more (often an N+1: one query per row of an earlier result).

## What is never kept

- **Secrets.** A header, query parameter or JSON or form field is masked when its name contains
  password, passwd, secret, token, authorization, cookie, api key, session, card number or cvv
  (case, `-` and `_` do not matter). `mask_fields` adds names; the defaults cannot be removed.
- **SQL values.** A statement is kept with its placeholders (`$1`, `?`). Bound values are never
  recorded.
- **Large or binary bodies.** A body over 64 KB, a multipart upload or a binary body is described
  (`(image/png, 2048 bytes; not kept)`), not stored.

Everything is kept in memory and is gone when the process stops.

## For your LLM

With the app running, print the last failed request as text:

```bash
cargo run -- kervan inspect last-error   # or: last, or an entry id
```

```text
Request #2: GET /api/posts -> 500 (1.9 ms)
Route: /api/posts

## Error
code: internal
message: Internal server error
detail: database error: ... no such column: users.birthday

## Route configuration (`kervan routes --explain`)
GET /api/posts  posts · paginate → kervan::handlers::paginate
  ...

## Steps that ran
1. query.parse
...

## SQL (3; values are not recorded)
3. [0.3 ms FAILED] SELECT "users"."id", ... "users"."birthday" FROM "users" WHERE ...
```

The text has what the client never sees (the internal error's detail) next to what the route is
meant to do. Paste it to your LLM, or let it run the command. The same text is at
`/_inspector/entries/{id}?format=llm`.

## The JSON routes

| Route | Answer |
|---|---|
| `GET /_inspector/entries` | the list, newest first; filters `status=4xx`, `errors=1`, `warned=1`, `path=text`, `before=<id>`, `limit=n` |
| `GET /_inspector/entries/{id}` | one whole entry (`?format=llm` for text) |
| `DELETE /_inspector/entries` | clears the list |
| `GET /_inspector/stream` | server-sent events, one per new request |

These routes are outside your `api.layer(..)` layers, so a permissive CORS layer does not open
them to other sites. They also refuse requests that a page from another site sends.

## What it does not see

- Work on another task: `tokio::spawn`, and events (`*_event`), which run on their own tasks.
- More than 200 queries or 200 log lines in one request (the rest are counted).
- Log lines, if you install your own `tracing` subscriber without its layer. `kervan::logging::init`
  adds it; with your own subscriber, add `.with(kervan::inspector::log_layer())`.
