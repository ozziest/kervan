# Inspector

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

`api.inspector(Inspector::new())` records every request in memory and serves the records at
`/_inspector` (a fixed path, not under `api.prefix`). Golden turns it on in debug builds only:
`if cfg!(debug_assertions) { api.inspector(Inspector::new()); }`.

- **Never in production.** A release build, or `KERVAN_ENV=production`, is a build error
  (`KERVAN-E061`); there is no option to allow it. A route of yours under `/_inspector` is
  `KERVAN-E062`.
- **Settings:** `Inspector::new().capacity(500)` (entries kept; the oldest goes first),
  `.mask_fields(["iban"])` (names masked on top of the defaults), `.slow_query(Duration::from_millis(100))`.
- **An entry:** method, path, the matched route pattern, status, duration; the request (headers,
  query parameters, body) and the response (headers, body); the handler steps (the same list as
  `x-kervan-steps`); every SQL statement with its duration (the text with its placeholders:
  bound values are never recorded); info, warn and error log events of the request; the error
  (`code`, `message`, and the logged detail of an internal error); warnings.
- **Masked, always:** every header, query parameter or JSON/form field whose name contains
  password, passwd, secret, token, authorization, cookie, api key, session, card number or cvv
  (case, `-` and `_` ignored) shows `"[masked]"`. `mask_fields` adds words; the defaults cannot
  be removed. Multipart bodies, bodies over 64 KB and non-text bodies are described
  (`"(image/png, 2048 bytes; not kept)"`), never kept.
- **Warnings:** a query at or over `slow_query`; the same SQL 5 times or more in one request
  (`same query 6 times (N+1?): ..`).
- **Logs** come from `kervan::logging::init`, which installs the inspector's log layer. With
  your own subscriber add it: `.with(kervan::inspector::log_layer())`.
- **Not recorded:** work on another task (`tokio::spawn`, events) and the inspector's own routes.
  Limits per entry: 200 queries and 200 log lines (the rest are counted).
- **Panel:** open `http://localhost:3000/_inspector` (the address is printed at start). A list
  with filters (status, path, errors, warnings) and, for the selected request, tabs: Request,
  Response, Steps, SQL, Logs, and a "Copy for LLM" button (the `?format=llm` text).
  `/_inspector#12/sql` opens entry 12 on its SQL tab. New requests appear as they finish. The page
  uses the docs site's look and loads no outside file (`script-src 'self'`).
- **JSON routes:**

| Route | Answer |
|---|---|
| `GET /_inspector/entries` | `{ "entries": [summary, ..] }`, newest first. Filters: `status=2xx` (1xx..5xx), `errors=1` (status ≥ 400), `warned=1`, `path=text` (contains), `before=<id>`, `limit=n` (default 50) |
| `GET /_inspector/entries/{id}` | the whole entry (404 `inspector.not_found` once pushed out) |
| `DELETE /_inspector/entries` | clears them (204) |
| `GET /_inspector/entries/{id}?format=llm` | the entry as plain text: error, warnings, the route's `--explain` text, the steps that ran, SQL, logs, request, response |
| `GET /_inspector/stream` | server-sent events: an `entry` event with the summary for each new request (the panel's live list) |

  A summary is `{ id, at, method, path, route, status, duration_ms, queries, error, warnings }`;
  the whole entry adds `request`, `response`, `steps`, `queries` (`[{ sql, duration_ms, ok }]`),
  `logs` (`[{ level, target, message }]`) and `error` (`{ code, message, detail }`).
- **Debugging a failed request:** with the app running, `cargo run -- kervan inspect last-error`
  prints that text for the last request with status ≥ 400 (`last`: the last request; `<id>`: one
  entry). Read it before guessing: it holds the internal error's detail the client never sees,
  and which SQL failed.
- These routes sit outside every `api.layer(..)` (a permissive CORS layer does not open them),
  answer `cache-control: no-store`, and refuse requests another site's page sends
  (`Sec-Fetch-Site: cross-site` or `same-site` → 403).
