# kervan-client

The JavaScript and TypeScript client for [Kervan](https://usekervan.com) APIs. A request is one
chain in Kervan's query language: fields, sort, filters, related rows and pages. Every failure is
one error type with the server's code. With types generated from your API, a field, sort, filter
or relation an endpoint does not open is a compile error.

No dependencies: it uses the platform's `fetch` (Node 20.3 or later, current browsers, Deno,
Bun). ESM only.

Not on npm yet. Build it from a checkout of the Kervan repository and install that folder:

```sh
cd kervan/kervan-client && npm install && npm run build
cd my-web-app && npm install /path/to/kervan/kervan-client
```

## Types from your API

The types come from your API's OpenAPI document, so the web app needs no access to the server
code and no Rust. In the web app:

```sh
npx kervan-client generate --url https://staging.example.com/api/openapi.json --out src/api.ts

# a protected document (--header can repeat)
npx kervan-client generate --url "$URL" --header "Authorization: Bearer $TOKEN" --out src/api.ts

# a file, e.g. from `cargo run -- kervan openapi > openapi.json` when the document is not served
npx kervan-client generate --file openapi.json --out src/api.ts
```

Without `--out` the types go to standard output. Run it again when an endpoint changes; in CI,
`git diff --exit-code src/api.ts` after it catches types that fell behind the API. Then:

```ts
import { createClient, isKervanError } from "kervan-client";
import type { Api } from "./api.ts";

const api = createClient<Api>({
  baseURL: "https://example.com/api",
  headers: async () => ({ Authorization: `Bearer ${await token()}` }),
  language: "tr",
  timeoutMs: 10_000,
});
```

Without `<Api>`, any resource, field and value is accepted.

## Reading

```ts
const page = await api
  .resource("posts")
  .paginate()
  .fields("id", "title")
  .sort("created_at", "desc")
  .where("user_id", 7)
  .where((q) => q.whereLike("title", "*rust*").orWhere("author.name", "Ada"))
  .with("author")
  .page(2, 20);

page.data;       // the rows, typed from the endpoint's view
page.pagination; // { total, lastPage, perPage, currentPage, from, to, hasNext }

const post = await api.resource("posts").show(1).with("author");
const found = await api.resource("posts").search("rust ownership");
const every = await api.resource("tags").all(); // only if the API has `.list_all()`

// A `cursor_paginate` endpoint: cursor pages.
const first = await api.resource("feed").cursor().perPage(20);
const second = await api.resource("feed").cursor().after(first.pagination.next!);
for await (const page of api.resource("feed").cursor().pages()) {
  page.data; // every page in turn; `pages("backward")` starts from the last one
}
```

- Nothing is sent until you `await` the query (or call `.send(options)`). Every method returns a
  new query.
- `where` joins with AND, `orWhere` with OR, a function makes a group. Operators: `=`, `<>`, `>`,
  `>=`, `<`, `<=`, `like`, `notLike`, `iLike`, `notILike`, `in`, `notIn`, `between`,
  `notBetween`, plus `whereNull` and `whereNotNull`. Each has a shortcut (`whereIn`,
  `orWhereBetween`, ...). `*` is the like wildcard.
- AND and OR are never mixed on one level: `.where(a).orWhere(b).where(c)` throws a
  `KervanQueryError` (`filter.ambiguous`). Write `.where(a).where(q => q.where(b).orWhere(c))`.
- `.withTrashed()` where the endpoint allows soft-deleted rows.
- `.options({ signal, headers, timeoutMs })` for one request.

## Writing

```ts
const created = await api.resource("posts").insert({ title: "Hello", body: "..", user_id: 7 });
await api.resource("posts").update(created.id, { title: "Hi", body: ".." });
await api.resource("posts").patch(created.id, { published: true });
await api.resource("posts").delete(created.id);
await api.resource("posts").forceDelete(created.id);

const { data, created: isNew } = await api.resource("tags").upsert({ name: "rust" });

// nested: /users/7/posts
await api.resource("users").item(7).resource("posts").insert({ title: "t", body: "b" });

// a custom route
await api.request("GET", "posts/stats", { query: { year: 2026 } });

// a file
const form = new FormData();
form.set("file", file);
await api.request("POST", "uploads", { body: form });
```

## Bulk writes

Where the API has `bulk_insert`, `bulk_patch`, `bulk_delete` or `bulk_force_delete`, the
resource has `bulkInsert`, `bulkPatch`, `bulkDelete` and `bulkForceDelete`. Each is one request and one transaction: every row is written, or
none.

```ts
// POST /api/users/bulk {"items": [..]} → the created rows, in the order of the items
const users = await api.resource("users").bulkInsert([
  { email: "ada@example.com", name: "Ada" },
  { email: "grace@example.com", name: "Grace" },
]);

// PATCH /api/posts/bulk {"ids": [1, 2], "set": {..}} → the updated rows, in the order of the ids
await api.resource("posts").bulkPatch([1, 2], { published: true });

// DELETE /api/posts/bulk {"ids": [1, 2]} → how many were deleted (soft-deleted, if the
// resource has soft delete)
const deleted = await api.resource("posts").bulkDelete([1, 2]);

// DELETE /api/posts/bulk/force {"ids": [1, 2]} → how many were deleted for real, soft-deleted
// rows included. Only on resources with soft delete.
const purged = await api.resource("posts").bulkForceDelete([1, 2]);

try {
  await api.resource("users").bulkInsert([{ email: "x@example.com", name: "X" }]);
} catch (error) {
  if (isKervanError(error, "validation")) {
    error.items?.["0"]?.name?.[0]?.code; // "min.chars": item 0, field `name`; nothing was written
  } else if (isKervanError(error, "item.not_found")) {
    error.params["missing"]; // bulkPatch, bulkDelete, bulkForceDelete: the ids that were not found
  }
}
```

- With generated types an item is typed like the endpoint's `insert` body, `set` like its `patch`
  body, and the ids like the key. A resource without the endpoint has no such method.
- `error.items` is keyed by the item's index in `items`, or by its id for `bulkPatch`.
- Bulk rows carry no `ETag`: `etagOf(row)` is `undefined` for them.

## Filtered writes

Where the API has `patch_where` or `delete_where`, start with any `where` method on the resource
and end with `.update(body)` or `.delete()`. The filter is built like a read's and sent as `q`.

```ts
// PATCH /api/posts?q={"user_id":7} {"published": false} → the updated rows
const unpublished = await api.resource("posts").where("user_id", 7).update({ published: false });

// DELETE /api/posts?q={"published":false} → how many were deleted (soft-deleted, if the
// resource has soft delete)
const removed = await api.resource("posts").where("published", false).delete();
```

- With generated types only the filters those endpoints open are accepted, and the body only
  their fillable fields. A resource without them has no `where` method of its own.
- More matching rows than the endpoint's `max_items` rejects with `bulk.too_many`; a missing
  filter with `filter.required`. Nothing is written in either case.

## Concurrent edits

On a resource with `.version(..)`, a write that would overwrite someone else's change is refused.
`etagOf(row)` gives the `ETag` of a row that `show`, `insert`, `upsert`, `update` or `patch`
returned (`undefined` for any other row, or when the resource has no version). Send it back with
`{ ifMatch }` on `update`, `patch`, `delete` or `forceDelete`:

```ts
import { etagOf, isKervanError } from "kervan-client";

const posts = api.resource("posts");
const post = await posts.show(7);

try {
  const saved = await posts.patch(7, { title: "New title" }, { ifMatch: etagOf(post) });
  // `saved` has the new ETag: use it for the next write
  await posts.delete(7, { ifMatch: etagOf(saved) });
} catch (error) {
  if (isKervanError(error, "precondition.failed")) {
    // 412: someone changed the post after you read it. Nothing was written.
    const fresh = await posts.show(7); // show it again, let the user decide
  }
  if (isKervanError(error, "precondition.required")) {
    // 428: this resource has `.require_if_match()`; every write needs `ifMatch`
  }
}
```

- The row stays a plain object: the ETag is kept beside it, not added as a field, so it never
  ends up in a body you send.
- Keep the row a call returned (or the one from the last write); a copy made with `{ ...post }`
  has no ETag.
- Without `ifMatch` the write is not conditional (the last write wins), unless the resource has
  `.require_if_match()`, which answers `428`.
- `ifMatch: "*"` only asks that the row still exists.
- In the browser, from another origin, the API's CORS must expose `ETag` and allow `If-Match`.

## Errors

```ts
try {
  await api.resource("users").insert({ name: "A", email: "no" });
} catch (error) {
  if (isKervanError(error, "validation")) {
    error.errors?.email; // [{ code: "email", params: { field: "email" }, message: ".." }]
  }
}
```

A `KervanError` has `status`, `code`, `message`, `params`, `errors` (on `validation`), `items`
(on the `validation` of a bulk write), `retryAfter` (on 429) and `response`. Decide by `code`. The client's own codes have status 0:
`client.network`, `client.timeout`, `client.invalid_json` and `client.unexpected_response`. A
request cancelled with your own `AbortSignal` rejects with the signal's reason.

## Signing in

A browser signed in with a session cookie needs only `credentials: "include"` (the API checks the
`Origin` of changing requests; there is no CSRF header to add). For bearer tokens:

```ts
import { bearer, createClient } from "kervan-client";

const auth = bearer({
  refresh: "auth/refresh",          // the refresh route after the base URL
  storage: { get, set },            // optional; in memory by default
  onSignedOut: () => showSignIn(),  // the refresh token was refused
});
const api = createClient<Api>({ baseURL: "https://api.example.com/api", auth });

await auth.signIn(await api.request("POST", "auth/login", { body: { email, password } }));
```

On `401 auth.expired` or `auth.required` to a request that carried the token, the client
refreshes **once** and sends the request once more. Requests that fail at the same time share
that one refresh, so a rotating refresh token is never sent twice (which would end the sign-in
with `auth.refresh_reused`). A refused refresh removes the tokens and calls `onSignedOut`.
`auth.signOut()` forgets the tokens here; call the API's logout route first to end the sign-in
there too.

## Settings

| Setting | What it does |
|---|---|
| `baseURL` | where the API's prefix is |
| `headers` | an object, or a function run before each request |
| `language` | `Accept-Language` |
| `timeoutMs` | `client.timeout` after this many milliseconds |
| `auth` | `bearer(..)`: the access token on each request, refreshed once when it expires |
| `credentials` | `fetch`'s `credentials` |
| `fetch` | another `fetch` implementation |
| `onRequest` | functions that may change the request before it is sent |
| `onResponse` | functions that see every answer |
| `onError` | functions that see each failure before it is thrown |

## Development

```sh
npm install
npm test               # unit tests and the filter contract
npm run check          # types, including compile-time checks against golden/api.ts
npm run test:golden    # against the golden app (builds it with cargo)
npm run build
```

The filters the tests build are stored in `test/contract/filters.json`; Kervan's Rust tests parse
each one and check that the server reads the same meaning.

MIT License.
