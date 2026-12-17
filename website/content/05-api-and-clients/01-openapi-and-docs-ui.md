+++
title = "OpenAPI and docs UI"
description = "An OpenAPI 3.1 document generated from your endpoint lines, a reference page for it, and what you document by hand."
+++

Every endpoint line already says what a request may send and what comes back: the fillable
columns and their rules, the opened query parameters, the view and the includes. Kervan turns
that into an OpenAPI 3.1 document. Serving it is off unless you ask:

```rust
api.openapi("/openapi.json");                                                   // the document
api.openapi_base(json!({ "info": { "title": "My API", "version": "1.0.0" } })); // your part of it
api.docs_ui("/docs");                                                           // a reference page
api.routes_endpoint("/routes");                                                 // ["GET /api/users", ..]
```

The document is built at startup either way: `cargo run -- kervan openapi > openapi.json`
prints it without serving, for client generators or a CI diff of the API. For web apps,
`npx kervan-client generate` turns it into types for [kervan-client](05-js-client.md).

## What it contains

- **Request bodies:** the fillable columns, typed from the schema. Rules become JSON Schema
  keywords: `min` and `max` become `minLength`, `minimum` or `minItems`; `email`, `uuid`, `url`
  and `date` become `format`; `in_list` becomes `enum`. Every rule is also named in the field's
  description. `reject_unknown()` adds `additionalProperties: false`.
- **Bulk bodies:** a [bulk endpoint](../02-core-concepts/11-bulk-operations.md)'s body is the
  list of the item schema its single-row form has (`items`, or `ids` and `set`), with `minItems`
  and the `maxItems` of `.max_items(n)`. Its `400` also lists `BulkValidationErrors` (`items`),
  and `bulk_patch` / `bulk_delete` / `bulk_force_delete` document the `404` with `params.missing`.
- **Responses:** the table's columns minus the view's hidden ones, plus the opened includes.
- **Parameters:** only what the endpoint opened, with exactly what it allows: `per_page` with
  its bounds, `fields`, `sort` and `with` as enum lists, `q` with a schema of the allowed
  fields and operators.
- **Names:** shapes live in `components/schemas` under names that describe them, such as
  `users.without_email` or `posts.with_author`. They do not change when routes move.

## What you document by hand

Kervan cannot see inside your functions. Three things need a line from you.

A **middleware**: what it requires, and what it answers.

```rust golden=src/middlewares.rs#admin_documented
```

`.rate_limited()` documents `429` with `Retry-After` and the limit headers. A plain function
middleware still runs, but adds nothing to the document.

A **custom route**: what it takes and what it returns.

```rust
users.route(route::get("/stats/{day}")).handler(stats).doc(
    RouteDocument::new("Sign-up counts of one day")
        .path_param("day", Shape::json(json!({ "type": "integer" })))
        .response(200, "The counts.", Shape::view(public_user()))
        .response(404, "No stats.", Shape::error()),
);
```

A **field a view map adds**: `.document_field("display_name", ColumnType::Text)`, as in
[views](../02-core-concepts/06-views.md).

The compiler cannot check that a handler really sends what its document says. Test it: the
golden project checks real responses against the document.

## The docs UI

`api.docs_ui("/docs")` serves an API reference page (Scalar) for the document. It needs
`api.openapi(..)` (`KERVAN-E031`).

![The docs UI for an endpoint: its query parameters with their bounds, the headers, the responses and an example answer](screenshots/docs-ui.png)

The page is locked down:

- Scalar is loaded as one pinned file with its integrity hash. If the CDN serves other bytes, the
  browser refuses to run them.
- A strict Content-Security-Policy allows only that script, and talks to your server only.
- Telemetry, the AI agent and the hosted client button are off.
