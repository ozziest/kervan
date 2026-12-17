+++
title = "Compression"
description = "Smaller answers with gzip or brotli, when the client asks for them."
+++

```rust
api.layer(CompressionLayer::new()); // tower_http::compression
```

The layer reads the request's `Accept-Encoding` and compresses the answer with one of the
encodings you enabled as crate features (`compression-gzip`, `compression-br`,
`compression-zstd`, `compression-deflate`). A client that does not ask gets the plain answer.
Small answers (under 32 bytes by default) and images stay as they are.

```text
GET /api/openapi.json
Accept-Encoding: gzip

200 OK
content-encoding: gzip
vary: accept-encoding
```

## When to leave it out

- A proxy or CDN already compresses: compressing twice costs CPU and saves nothing.
- Answers are tiny: a list of ten rows does not get much smaller.

## Request bodies

`CompressionLayer` compresses answers only. Accepting compressed request bodies is a separate
layer (`RequestDecompressionLayer`). If you add it, remember that `request_body_limit` counts the
bytes as they arrive, before decompression; a small compressed body can grow very large.
