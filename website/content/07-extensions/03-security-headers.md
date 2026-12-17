+++
title = "Security headers"
description = "What helmet does in Node: a few response headers that tell browsers to be careful."
+++

Node projects usually add `helmet`. In Rust there is no single package; each header is one
`SetResponseHeaderLayer`. For a JSON API these five are enough:

```rust golden=src/layers.rs#security_headers
```

| Header | What it stops |
|---|---|
| `x-content-type-options: nosniff` | a browser guessing that a JSON answer is HTML or a script |
| `x-frame-options: DENY` | another site showing the API in a frame (clickjacking) |
| `content-security-policy: default-src 'none'` | an answer opened in a browser from running a script or loading anything |
| `referrer-policy: no-referrer` | the URL leaking to other sites through links |
| `strict-transport-security` | a later visit over plain HTTP; browsers ignore it on HTTP answers |

## `if_not_present`

`if_not_present` adds a header only when the answer has none. The docs UI sets its own
`content-security-policy` (it loads a script), and a handler can set one too:

```rust
Ok(Response::ok(body).header("content-security-policy", "default-src 'self'"))
```

Use `SetResponseHeaderLayer::overriding(..)` instead when the layer must always win.

## What Kervan already does

- JSON answers carry `content-type: application/json`.
- `x-powered-by: Kervan` is on by default. Turn it off with
  `AppConfig { powered_by_header: false, .. }`.
- Error messages never echo what the client sent, so an error page cannot carry a script.

## Behind a proxy

If nginx, a load balancer or a CDN already sets these headers, keep them in one place. With
`if_not_present` the layer does not add a second copy to an answer that already has the header,
but the proxy can add its own on top.
