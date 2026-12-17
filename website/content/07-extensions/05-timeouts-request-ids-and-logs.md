+++
title = "Timeouts, request ids and logs"
description = "Stop slow requests, give every request an id, and log one line per request."
+++

## Timeout

```rust
api.layer(TimeoutLayer::with_status_code(StatusCode::SERVICE_UNAVAILABLE, Duration::from_secs(10)));
```

A request still running after 10 seconds gets a `503` and its work is dropped. The future is
dropped where it stands: an open transaction rolls back, because it was never committed. An
`after_commit` event that already started on its own task keeps running.

Pick the limit from your slowest real endpoint, and keep it below the proxy's own timeout so
the client sees your answer, not the proxy's.

## Request ids

```rust
api.layer(PropagateRequestIdLayer::x_request_id()); // copies x-request-id to the response
api.layer(SetRequestIdLayer::x_request_id(MakeRequestUuid)); // first: an id when none came
```

Every request gets an `x-request-id`: the one it came with, or a new UUID. The same value goes
back in the response. A user who reports a problem can send the id, and you find the request in
the logs.

The client can choose the id. Use it to find log lines, never to decide anything. If your proxy
sets the header, it is the proxy's value that arrives.

## Access log

Kervan logs its own steps at `debug` and SQL at `trace`. A line per request comes from
`TraceLayer`:

```rust golden=src/layers.rs#access_log
```

```text
INFO request{method=GET path="/api/health" id="abc-1"}: finished processing request latency=0 ms status=200
```

The id is in the line because the access log is added before the request-id layers, so it runs
after them. The query string is left out on purpose: it can carry search words or emails. The
default `TraceLayer` spans can include headers; this one does not, so a bearer token never
reaches the log.

The log level comes from `kervan::logging::init("info")` or `RUST_LOG`.

## OpenTelemetry

With the cargo feature `otel`, one line sends Kervan's traces and metrics to an OpenTelemetry
collector, or any backend that accepts OTLP/HTTP:

```rust
let _otel = kervan::otel::init("info,kervan::sql=debug", "http://localhost:4318", "my-api")?;
```

- Each request is a span named after its route (`GET /api/users/{id}`), with the status code.
- Each SQL statement is a child span at `debug` level. It holds the statement with its
  placeholders; parameter values never leave the process.
- The steps `cargo run -- kervan routes --explain` lists are events in the request span
  (`kervan::step=debug`).
- The metrics of [`api.metrics(..)`](../04-running-in-production/04-deployment.md#metrics) are
  pushed every 60 seconds.
- A `traceparent` header continues a trace only when it comes from a proxy you trust in
  `AppConfig.client_ip`; anyone else starts a new trace, so a client cannot attach its requests
  to another trace.

Keep the returned guard until `main` returns: dropping it sends what is left.
