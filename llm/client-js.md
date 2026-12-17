# JavaScript and TypeScript client

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

`kervan-client` (folder `kervan-client/`; not on npm yet) is the client for web apps and Node: one chain per
request, in the query language of "Query language" in [queries.md](queries.md). There is no client for other languages: give them
the OpenAPI document (`kervan openapi`) and an OpenAPI generator.

```ts golden=client/example.ts#client_setup
import { bearer, createClient, isKervanError } from "kervan-client";
import type { Api } from "../api.ts"; // npx kervan-client generate --url <document> --out api.ts

export const api = createClient<Api>({
  baseURL: "http://localhost:3000/api",
  language: "tr", // Accept-Language: error messages in Turkish
  timeoutMs: 10_000,
  headers: async () => ({ Authorization: `Bearer ${await currentToken()}` }),
});
```

- `npx kervan-client generate --url https://staging.example.com/api/openapi.json --out src/api.ts`
  writes the types from the OpenAPI document; the web app needs no access to the server code.
  `--header "Authorization: Bearer $TOKEN"` (repeatable) for a protected document; `--file
  openapi.json` for a file (`cargo run -- kervan openapi > openapi.json`) when the document is
  not served. The types have, per
  resource (`users`, `users.posts` under a parent), each built-in endpoint's row, body, `fields`,
  `sort`, `with`, filters (field by field, operator by operator) and whether `trashed` is open.
  A field, sort, filter, relation or endpoint the API does not open is a **compile error**.
  Regenerate after every endpoint change (in CI: generate, then `git diff --exit-code`); review
  its diff like the OpenAPI one. Without `<Api>`
  every name and value is accepted.
- Settings: `baseURL` (with the prefix), `headers` (an object, or a function run before each
  request), `language`, `timeoutMs`, `auth` (`bearer(..)`, below), `credentials`, `fetch`, and
  `onRequest` / `onResponse` / `onError` hooks (async; `onRequest` returns the request it may
  change).

**Signing in ([auth.md](auth.md)).** A session cookie: `credentials: "include"` and nothing else. The API
checks `Origin`, so there is no CSRF header to send:

```ts golden=client/example.ts#client_cookie
// The browser keeps the HttpOnly cookie; the client only sends it. No token code, no CSRF
// header: the API checks the Origin of changing requests against its trusted origins.
const web = createClient<Api>({ baseURL: "http://localhost:3000/api", credentials: "include" });
await web.request("POST", "auth/login", { body: { email: "ada@example.com", password: "a long password" } });
const me = await web.request<{ id: number; name: string }>("GET", "auth/me");
await web.request("POST", "auth/logout");
```

Bearer tokens: `auth: bearer(..)`. You hand each sign-in over with `auth.signIn(answer)`. The
client never takes it from an answer by itself.

```ts golden=client/example.ts#client_bearer
const auth = bearer({
  refresh: "auth/refresh", // after the base URL
  storage: {
    get: () => JSON.parse(localStorage.getItem("tokens") ?? "null"),
    set: (tokens) => localStorage.setItem("tokens", JSON.stringify(tokens)),
  }, // in memory when left out
  onSignedOut: () => showSignIn(), // the refresh token was refused: sign in again
});
const app = createClient<Api>({ baseURL: "https://api.example.com/api", auth });

const answer = await app.request("POST", "auth/login", { body: { email: "ada@example.com", password: ".." } });
await auth.signIn(answer); // you hand the sign-in over; the client never picks it up by itself
await app.resource("posts").paginate().page(1); // Authorization: Bearer <access token>
// An expired token: one refresh (shared by requests that fail at the same time), then the
// request once more.

const kept = await auth.tokens();
await app.request("POST", "auth/logout", { body: { refresh_token: kept?.refreshToken } });
await auth.signOut(); // forgets the tokens here
```

- A `401` with `auth.expired` (JWT) or `auth.required` (an opaque token that expired) to a
  request that carried the token leads to **one** refresh, then the request is sent once more. It
  never loops. Requests that fail at the same time share that refresh, so a rotating refresh
  token is never sent twice. Sending it twice would end the sign-in with `auth.refresh_reused`.
- A refused refresh removes the tokens, calls `onSignedOut(error)` and throws the request's own
  error. A network failure keeps the tokens. A refresh token in a cookie: the refresh is sent with
  an empty body. A reusable refresh token is kept when the answer has none.
- Without `refresh`, an expired token signs out. An `Authorization` header you set yourself wins
  and is never refreshed. `onError` runs once, for the error the caller gets.
- Do not write your own refresh-on-401 wrapper around `fetch`: without a shared refresh, parallel
  requests send the same rotating token twice.

```ts golden=client/example.ts#client_read
const page = await api
  .resource("posts")
  .paginate() // GET /api/posts
  .fields("id", "title", "user_id") // ?fields=   only columns the endpoint allows
  .sort("created_at", "desc") // ?sort=-created_at
  .where("user_id", 7) // ?q={"user_id":7,..}
  .where((q) => q.whereLike("title", "*rust*").orWhere("author.name", "Ada")) // a group
  .with("author") // ?with=author
  .page(2, 20); // ?page=2&per_page=20
page.data[0]?.author?.display_name; // typed from the endpoint's view
page.pagination.total;

const post = await api.resource("posts").show(1).with("author"); // GET /api/posts/1?with=author
const found = await api.resource("posts").search("rust ownership").page(1); // GET /api/posts/search?text=..
```

- A read starts with its endpoint (`paginate()`, `search(text)`, `all()`, `show(id)`), then
  chains. Nothing is sent until `await` (or `.send(options)`); every method returns a new query,
  so a query can be kept and extended. `.options({ signal, headers, timeoutMs })` per request.
- Concurrent edits (a resource with `.version(..)`, [concurrency.md](concurrency.md)): `etagOf(row)` is the `ETag` the
  server sent with a row from `show`, `insert`, `upsert`, `update` or `patch` (`undefined`
  otherwise; rows stay plain objects). Writes take `{ ifMatch }`:
  `await posts.patch(1, { title }, { ifMatch: etagOf(post) })`; a `412 precondition.failed`
  `KervanError` means someone changed the row since: show it again and let the user decide.
- `where(field, value)`, `where(field, op, value)`, `where(q => q...)` (a group); `orWhere` the
  same with OR. Operators: `=`, `<>`, `>`, `>=`, `<`, `<=`, `like`, `notLike`, `iLike`,
  `notILike`, `in`, `notIn`, `between`, `notBetween`, and `whereNull` / `whereNotNull`. Every
  operator has `where..` / `orWhere..` shortcuts (`whereIn`, `orWhereBetween` ...). `*` is the
  like wildcard.
- **AND and OR are never mixed on one level** (as on the server): `.where(a).orWhere(b).where(c)`
  throws `KervanQueryError` (`filter.ambiguous`) when the third condition is added. Group:
  `.where(a).where(q => q.where(b).orWhere(c))`. Empty groups, `in` lists outside 1 to 100,
  `between` without two values, `null` with another operator than `=` / `<>`, more than 40
  conditions and more than 6 levels are refused before sending, with the server's code.
- `.withTrashed()` only compiles when the endpoint has `.with_trashed()`. `.page(n, perPage?)`
  and `.perPage(n)` only on paginate and search.
- A `cursor_paginate` endpoint is `cursor()`: `.after(next)`, `.before(previous)`, `.last()`,
  `.perPage(n)`, and `pages()` walks every page one request at a time
  (`for await (const page of api.resource("feed").cursor().pages()) ..`; `pages("backward")`
  from the last page). The answer is `CursorPage<Row>`.

```ts golden=client/example.ts#client_write
const created = await api.resource("posts").insert({ title: "Hello", body: "..", user_id: 7, published: true }); // 201
await api.resource("posts").patch(created.id, { title: "Hello again" }); // PATCH /api/posts/{id}
const tag = await api.resource("tags").upsert({ name: "rust" }); // PUT /api/tags
tag.created; // true: 201, false: 200 (it existed)
const mine = await api.resource("users").item(7).resource("posts").paginate(); // GET /api/users/7/posts
await api.request("GET", "health"); // a custom route
```

- `insert` → the row (201), `update` / `patch(id, body)` → the row, `upsert` →
  `{ data, created }`, `delete` / `forceDelete(id)` → nothing (204). A body is the endpoint's
  fillable columns, or `FormData` for multipart.
- An insert with `.nested(..)` ([nested-writes.md](nested-writes.md)) takes the relation keys in the same body, and its result
  has them, typed (optional: present only when the body sent them):

```ts golden=client/example.ts#client_nested
// POST /api/posts with `tags`: the post and its tag links in one request, one transaction.
const tagged = await api.resource("posts").insert({ title: "Tagged", body: "..", user_id: 7, tags: [1, 2] });
tagged.tags?.map((t) => t.name); // the linked tags, typed; absent when the body did not send `tags`
```

```ts golden=client/example.ts#client_bulk
// One request, one transaction, all or none (the routes are admin-only in the golden app).
const users = await api.resource("users").bulkInsert([
  { email: "ada@example.com", name: "Ada" },
  { email: "grace@example.com", name: "Grace" },
]); // POST /api/users/bulk → the rows, in order
await api.resource("posts").bulkPatch([1, 2], { published: true }); // PATCH /api/posts/bulk → the rows
const deleted = await api.resource("posts").bulkDelete([1, 2]); // DELETE /api/posts/bulk → 2 (soft)
await api.resource("posts").bulkForceDelete([1, 2]); // DELETE /api/posts/bulk/force → 2, for real
try {
  await api.resource("users").bulkInsert([{ email: "x@example.com", name: "X" }]);
} catch (error) {
  if (isKervanError(error, "validation")) {
    error.items?.["0"]?.name?.[0]?.code; // "min.chars": item 0, field name; nothing was written
  } else if (isKervanError(error, "item.not_found")) {
    error.params["missing"]; // bulkPatch, bulkDelete, bulkForceDelete: the ids that were not found
  }
}
```

Filtered writes (`patch_where`, `delete_where`, [bulk.md](bulk.md)): start with any `where` method on the
resource, end with `.update(body)` (the rows) or `.delete()` (how many). The filter is sent as
`q`; the types allow only the filters those endpoints open.

```ts golden=client/example.ts#client_where
// The rows a filter matches: the same `where` methods as a read, then `.update` or `.delete`.
const unpublished = await api
  .resource("posts")
  .where("user_id", 7)
  .update({ published: false }); // PATCH /api/posts?q={"user_id":7} → the rows
const removed = await api
  .resource("posts")
  .where("published", false)
  .delete(); // DELETE /api/posts?q={"published":false} → how many (soft)
// More matching rows than the endpoint's max_items: `bulk.too_many`, nothing written.
```

- `bulkInsert(items)` → the rows in the order of `items`; `bulkPatch(ids, set)` → the rows in
  the order of `ids`; `bulkDelete(ids)` and `bulkForceDelete(ids)` → how many were deleted. They
  exist only where the API has `bulk_insert` / `bulk_patch` / `bulk_delete` /
  `bulk_force_delete` ([bulk.md](bulk.md)). An item is typed like `insert`'s body,
  `set` like `patch`'s.
- A failing item: `KervanError` with `code: "validation"` and `items` (the item's index, or its
  id on `bulkPatch`, then its fields). An id that is not found: `404 item.not_found` with
  `params.missing`. Either way nothing was written.
- Bulk rows carry no ETag: `etagOf(row)` is `undefined` for them; read a row with `show` before a
  conditional write.
- Nested: `.resource("users").item(id).resource("posts")`, the segments the API declares with
  `.under(..)`. Custom routes: `api.request(method, path, { query, body })`.

```ts golden=client/example.ts#client_errors
try {
  await api.resource("users").insert({ name: "A", email: "not an email" });
} catch (error) {
  if (isKervanError(error, "validation")) {
    error.errors?.email?.[0]?.code; // "email"
  } else if (isKervanError(error)) {
    error.status; // 404, 429 (error.retryAfter), 0 for client.network / client.timeout
  }
}
```

- Every failure is a `KervanError` (`status`, `code`, `message`, `params`, `errors` on
  `validation`, `items` on the `validation` of a bulk write, `retryAfter` on 429). Client-side codes have status 0: `client.network`,
  `client.timeout`, `client.invalid_json`, `client.unexpected_response` (an error without a Kervan
  body, e.g. a proxy page). A request cancelled with your own `AbortSignal` rejects with the
  signal's reason.
