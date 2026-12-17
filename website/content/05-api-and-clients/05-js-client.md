+++
title = "JavaScript client"
description = "kervan-client: a typed query builder for web apps and Node. The fields, sorts, filters and relations your endpoints open are checked by the compiler."
+++

`kervan-client` is the client for Kervan APIs in browsers and Node. A request is one chain in
Kervan's query language (fields, sort, filters, related rows, pages), and every failure is one
error type with the server's code.

Not on npm yet. Build it from a checkout of the Kervan repository and install that folder:

```sh
cd kervan/kervan-client && npm install && npm run build
cd my-web-app && npm install /path/to/kervan/kervan-client
```

It has no dependencies: it uses the platform's `fetch` (Node 20.3 or later, any current
browser, Deno, Bun). There is no client for other languages: give them the OpenAPI document and
an OpenAPI generator.

## Types from your API

Your endpoint lines already say what each endpoint opens, and the OpenAPI document says it to
anyone who can read the document. The client's `generate` command turns the document into
TypeScript. It runs in the web app's project; it needs no access to the server code, and no Rust:

```sh
npx kervan-client generate --url https://staging.example.com/api/openapi.json --out src/api.ts
```

- A protected document: add `--header "Authorization: Bearer $TOKEN"` (repeatable).
- A document that is not served (for example, off in production): the backend writes it with
  `cargo run -- kervan openapi > openapi.json`, and you read it with `--file openapi.json`.
- In CI: run the command, then `git diff --exit-code src/api.ts` fails when the API has changed
  and the types were not updated.

The file has your rows and bodies, and per endpoint the columns `?fields=` may pick, the columns
`?sort=` may use, the relations `?with=` may add, and each filter field with the operators it
allows. Give it to the client:

```ts golden=client/example.ts#client_setup
```

Now a column the endpoint does not open, an operator it does not allow, or an endpoint the
resource does not have is a compile error, not a `400` at run time. Run the command again when
an endpoint changes, and review the diff of the file like you review the code. Without `<Api>`
the client accepts any name and value.

## Reading

A read starts with its endpoint, then chains. Nothing is sent until you `await` it:

```ts golden=client/example.ts#client_read
```

- Every method returns a new query, so you can keep one and extend it in several ways.
- `where` joins with AND, `orWhere` with OR, and a function makes a group in parentheses. Every
  operator has its own shortcut: `whereIn`, `whereBetween`, `whereNull`, `orWhereLike` and so on.
  `*` is the wildcard of `like`.
- Kervan never mixes AND and OR on one level, because people and SQL read `a AND b OR c`
  differently. The client refuses it when you write it (`KervanQueryError` with code
  `filter.ambiguous`), so you put the conditions that belong together in a group.
- What the server would refuse anyway is refused before sending, with the same code: an empty
  group, an `in` list outside 1 to 100 values, more than 40 conditions or 6 levels.
- `.options({ signal, headers, timeoutMs })` sets one request's options; `.send(options)` sends
  it explicitly.
- A `cursor_paginate` endpoint is `cursor()`. Move with `.after(page.pagination.next)`,
  `.before(page.pagination.previous)` or `.last()`, or let `pages()` walk every page, one request
  at a time:

```ts
for await (const page of api.resource("feed").cursor().perPage(50).pages()) {
  show(page.data); // stop the loop to stop reading
}
```

## Writing

```ts golden=client/example.ts#client_write
```

A body is the endpoint's fillable columns, or `FormData` for a file upload. `upsert` tells you
whether the row was created. Nested resources follow the segments you declared with `.under(..)`.

## Nested writes

An insert, update or patch with [nested writes](../02-core-concepts/12-nested-writes.md) takes the relation keys in
the same body, and the row it returns has them. Both are in the generated types: the body key is
typed by the `.create([..])` columns (the key type, for links; the hook's type, for `.input`), and the result key is optional,
because it is there only when the body sent it.

```ts golden=client/example.ts#client_nested
```

A failed related row is a `validation` error whose field names are paths: `author.email`,
`comments.1.body`. Nothing was written.

## Bulk writes

Where the API has [bulk endpoints](../02-core-concepts/11-bulk-operations.md), the resource has
`bulkInsert`, `bulkPatch`, `bulkDelete` and `bulkForceDelete`. Each is one request and one transaction: every row is
written, or none.

```ts golden=client/example.ts#client_bulk
```

| Method | Request | Resolves to |
|---|---|---|
| `bulkInsert(items)` | `POST /{path}/bulk` `{"items": [..]}` | the created rows, in the order of `items` |
| `bulkPatch(ids, set)` | `PATCH /{path}/bulk` `{"ids": [..], "set": {..}}` | the updated rows, in the order of `ids` |
| `bulkDelete(ids)` | `DELETE /{path}/bulk` `{"ids": [..]}` | how many rows were deleted (soft-deleted, with soft delete) |
| `bulkForceDelete(ids)` | `DELETE /{path}/bulk/force` `{"ids": [..]}` | how many rows were deleted for real, soft-deleted ones included |

- With generated types an item is typed like the endpoint's `insert` body and `set` like its
  `patch` body (only the fields `bulk_patch` makes fillable); the ids have the key's type. A
  resource without the endpoint has no such method.
- A failing item rejects with `KervanError` `validation` and `error.items`: the item's index in
  `items` (or its id for `bulkPatch`), then its fields. An id that is not found rejects with
  `item.not_found` and `error.params.missing`. Nothing was written in either case.
- Bulk rows carry no ETag (`etagOf` gives `undefined`). Read a row with `show` before a
  conditional write.

## Filtered writes

Where the API has [`patch_where` or `delete_where`](../02-core-concepts/11-bulk-operations.md#by-a-filter-patch_where-and-delete_where),
start with any `where` method on the resource and end with `.update(body)` or `.delete()`. The
filter is built like a read's and sent as `q`.

```ts golden=client/example.ts#client_where
```

| Call | Request | Resolves to |
|---|---|---|
| `.where(..).update(body)` | `PATCH /{path}?q=..` with the body | the updated rows |
| `.where(..).delete()` | `DELETE /{path}?q=..` | how many rows were deleted (soft-deleted, with soft delete) |

- With generated types only the filters those endpoints open are accepted, and the body only
  their fillable fields. A resource without them has no `where` method of its own.
- More matching rows than the endpoint's `max_items` rejects with `bulk.too_many`, and a missing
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
- In the browser, from another origin, the API's CORS must expose `ETag` and allow `If-Match`
  ([CORS](../07-extensions/02-cors.md)). The server side is on [Concurrent edits](../02-core-concepts/10-concurrent-edits.md).

## Errors

```ts golden=client/example.ts#client_errors
```

Every failure is a `KervanError` (`status`, `code`, `message`, `params`, `errors` on a
`validation`, `items` on the `validation` of a bulk write, `retryAfter` on a `429`). Decide by
`code`, never by `message`: the codes are the ones on
the [errors page](03-errors.md), plus four from the client itself (status 0): `client.network`,
`client.timeout`, `client.invalid_json` and `client.unexpected_response` (an error without a
Kervan body, such as a proxy's page). A request you cancel with your own `AbortSignal` rejects
with your signal's reason.

## Permissions

Endpoints with `.can([..])` on the server return what the caller may do with each row, typed in
the generated client. A refused write is a `403` with the code `authorization.denied` and the
policy's reason ([Actor and policies](../03-business-logic/10-actor-and-policies.md)):

```ts golden=client/example.ts#client_policy
```

## Signing in

A browser signed in with a **session cookie** needs nothing but `credentials`. The browser keeps
the HttpOnly cookie and the client only sends it. The API checks the `Origin` of changing
requests against the guard's trusted origins, so there is no CSRF header to add:

```ts golden=client/example.ts#client_cookie
```

With a **bearer token** (a mobile app, or an SPA on another site), give the client
`auth: bearer(..)`:

```ts golden=client/example.ts#client_bearer
```

- Each request carries `Authorization: Bearer <access token>` once you hand a sign-in to
  `auth.signIn(answer)`. The client never takes it from an answer by itself.
- An answer of `401` with `auth.expired` (a JWT) or `auth.required` (an opaque token that
  expired) to a request that carried the token: the client refreshes once and sends the request
  once more. A request that fails again fails with its error. It never loops.
- Requests that fail at the same time wait for **one** refresh. With `Refresh::rotating(..)` a
  second refresh would send a token that was already used, and the server would end the whole
  sign-in (`auth.refresh_reused`). A request that failed with a token that has meanwhile been
  replaced is sent again without refreshing.
- A refused refresh (`401`): the tokens are removed, `onSignedOut(error)` runs, and the request
  fails with its own error. A refresh with no answer (network) keeps the tokens.
- A refresh token kept in a cookie (`.in_cookie(..)`): the refresh is sent with an empty body,
  and `credentials` decides whether the browser sends the cookie. A reusable refresh token is kept
  when the refresh answer has none.
- Without `refresh`, an expired token signs out. `onError` runs once, for the error you get.
- An `Authorization` header you set yourself wins and is never refreshed.

## Settings

| Setting | What it does |
|---|---|
| `baseURL` | where the API's prefix is: `https://example.com/api` |
| `headers` | sent with every request; a function runs before each request (a fresh token) |
| `language` | `Accept-Language`, for messages in one of the app's languages |
| `timeoutMs` | fails with `client.timeout` after this many milliseconds |
| `auth` | `bearer(..)`: sends the access token and refreshes it once when it expires |
| `credentials` | `fetch`'s `credentials` (`"include"` sends cookies to another origin) |
| `fetch` | another `fetch` (tests, server runtimes) |
| `onRequest` | one or more functions that may change the request before it is sent |
| `onResponse` | one or more functions that see every answer, errors too |
| `onError` | one or more functions that see each failure before it is thrown |
