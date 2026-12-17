+++
title = "CORS"
description = "Let a web app on another origin call the API from the browser, and no one else."
+++

A browser blocks a page on `https://blog.example.com` from reading answers from
`https://api.example.com` unless the API says that origin is allowed. Calls from servers,
mobile apps and `curl` are not affected: CORS is a browser rule.

```rust golden=src/layers.rs#cors
```

```rust
api.layer(layers::cors());
```

## What each line does

- `allow_origin`: the origins that get an `access-control-allow-origin` header. Other origins
  get none, so the browser does not hand them the response.
- `allow_methods` and `allow_headers`: what a browser may send after a preflight. List
  `authorization` when the web app sends a bearer token, `content-type` for JSON bodies, and
  `accept-language` if it asks for a language.
- `expose_headers`: response headers the page's JavaScript may read. A browser hides everything
  else beyond a few simple ones.
- `max_age`: how long the browser caches the preflight answer.

## Preflight

Before a `POST` with JSON or an `Authorization` header, the browser sends `OPTIONS` with
`Origin` and `Access-Control-Request-Method`. The CORS layer answers it itself, so no Kervan
middleware or endpoint runs for it.

```text
OPTIONS /api/posts
Origin: http://localhost:5173
Access-Control-Request-Method: POST

200 OK
access-control-allow-origin: http://localhost:5173
access-control-allow-methods: GET,POST,PUT,PATCH,DELETE
access-control-max-age: 600
```

## Origins from configuration

The list can come from the environment, read once at startup. A value that is not a valid
header stops the server there, not on the first request:

```rust
let origins: Vec<HeaderValue> = kervan::env::or("CORS_ORIGINS", "http://localhost:5173")
    .split(',')
    .map(|o| HeaderValue::from_str(o.trim()).expect("CORS_ORIGINS: not a valid origin"))
    .collect();
api.layer(CorsLayer::new().allow_origin(origins).allow_methods([Method::GET, Method::POST]));
```

## Things to avoid

- `CorsLayer::permissive()` and `AllowOrigin::any()` let every site call the API from its
  visitors' browsers. That is fine for a public, read-only API with no cookies. It is wrong for
  an API that uses cookies or tokens the browser holds.
- A wildcard origin together with `allow_credentials(true)` is invalid, and tower-http panics on
  it. List the origins instead.
- CORS is not access control. It only tells browsers what to allow. Who may call an endpoint is
  decided by your [middleware](../03-business-logic/04-middleware-and-auth.md).
