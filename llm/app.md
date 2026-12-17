# Application files: `main.rs`, `lib.rs`, `app.rs`

Part of the Kervan guide for coding agents. Read [LLM.md](../LLM.md) first: its rules apply here, and its index says which other file covers what.

```rust golden=src/main.rs#main
// No `#[tokio::main]`: the runtime is created explicitly.
fn main() -> Result<(), kervan::Error> {
    dotenvy::dotenv().ok();
    kervan::logging::init("info");
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(run())
}

async fn run() -> Result<(), kervan::Error> {
    let config = AppConfig {
        host: kervan::env::or("APP_HOST", "localhost"),
        port: kervan::env::or("APP_PORT", "3000").parse()?,
        ..AppConfig::default()
    };
    let db = Database::connect(&kervan::env::required("DATABASE_URL")?).await?;
```

Then, in the same `run`, migrations: `cargo run -- migrate` applies what is not applied yet and
exits (`migrate status` lists, `migrate revert` undoes the last one when it has a `.down.sql`):

```rust golden=src/main.rs#migrate
// `cargo run -- migrate [status | revert]` works on migrations/<backend>/ and exits.
let args: Vec<String> = std::env::args().skip(1).collect();
if args.first().map(String::as_str) == Some("migrate") {
    return golden::migrate::migrations(&db)
        .command(&db, &args[1..])
        .await;
}
```

An app with one database writes `kervan::migrate::Migrations::new("migrations")` there. Then the
state, the app and `run()` (it serves, or handles `kervan routes ..`):

```rust golden=src/main.rs#serve
let state = AppState::new(
    Arc::new(Mailer::new()),
    kervan::env::required("ADMIN_TOKEN")?,
    kervan::env::or("UPLOAD_DIR", "uploads").into(),
);

// OpenSearch when SEARCH_URL is set. Otherwise an index in this process: empty at every start,
// so it is rebuilt from the database below. Fine for trying the API, not for production.
let search_url = kervan::env::or("SEARCH_URL", "");
let search: Arc<dyn SearchEngine> = if search_url.is_empty() {
    Arc::new(MemoryEngine::new())
} else {
    Arc::new(
        OpenSearch::connect(&search_url)
            .map_err(|e| kervan::Error::Config(e.to_string()))?
            .index_prefix("golden"),
    )
};

let app = golden::build(config, db, state, search)?;
if search_url.is_empty() && std::env::args().nth(1).is_none() {
    app.ensure_search_indexes().await?;
    app.reindex_search("posts").await?;
}
// `cargo run -- kervan routes` prints the routes instead of serving;
// `cargo run -- kervan search create` creates the OpenSearch indexes.
app.run().await
```

Stopping: `app.run()` / `app.serve()` stop on SIGTERM (Docker, Kubernetes, systemd) or Ctrl-C.
They take no new connections, wait for running requests, then for running events and queued
search syncs, together at most `AppConfig::shutdown_timeout` (30 s), log a `warn` with what was
left, close the pool and return; return from `main` then. `app.serve_until(future)` stops when
your future completes instead. Keep the timeout under the platform's kill timeout (Kubernetes:
`terminationGracePeriodSeconds`, 30 s by default).

Deploying: `kervan new` writes a `Dockerfile` (cargo-chef build, `distroless/cc-debian13:nonroot`
runtime, `migrations/` copied, `APP_HOST=0.0.0.0`, exec-form entrypoint so SIGTERM reaches the
app) and a `.dockerignore` (`.env`, `*.db*`, `target/`). Run `your-app migrate` as a release step
before the new version starts. Production: `KERVAN_ENV=production`, no inspector, TLS ending at
the proxy, `AppConfig::client_ip` set behind a proxy, `sslmode=verify-full` ("Database URLs and TLS" in [databases.md](databases.md)). The website's
deployment page has the full checklist.

Metrics (`kervan::metrics`), in the Prometheus text format:

```rust
api.metrics("/metrics").middleware(scraper_only);   // GET {prefix}/metrics, guarded
api.metrics("/metrics").public("internal network only");   // or open, with a reason
```

- Neither a middleware nor `.public(why)`, both, an empty reason, or two `api.metrics(..)`:
  `KERVAN-E102`. Open metrics show every route and its traffic.
- `kervan_requests_total{route,method,status}`, `kervan_request_seconds` (histogram, buckets
  5 ms to 10 s) by `route` and `method`, `kervan_db_pool_connections`, `kervan_db_pool_idle`,
  `kervan_cache_{hits,misses,errors}_total`, `kervan_search_queue_depth`,
  `kervan_events_running`, `kervan_events_failed_total`.
- `route` is the template (`/api/users/{id}`), never the raw path; a request that matched no
  route is `route="unmatched"`. Counters belong to the process and start at zero on restart.
- Health and inspector routes are not counted.

OpenTelemetry (cargo feature `otel`, `kervan::otel`), over OTLP/HTTP:

```rust
let _otel = kervan::otel::init("info", &kervan::env::required("OTEL_ENDPOINT")?, "my-api")?;   // instead of logging::init; keep the guard until main returns
```

- Spans: one per request, named `METHOD /route/{template}` (fields `http.request.method`,
  `http.route`, `http.response.status_code`); one child span per SQL statement
  (`kervan::sql`, debug level, `db.query.text` with placeholders, never parameter values); the
  `--explain` steps are events in the request span (`kervan::step`, debug). Turn them on with
  the directive: `"info,kervan::sql=debug,kervan::step=debug"`.
- Metrics: the names of `api.metrics(..)` above, pushed every 60 s; no endpoint needed.
- An incoming `traceparent` continues its trace only when the TCP peer is a proxy
  `AppConfig::client_ip` trusts; any other request starts a new trace.
- Your own subscriber: `kervan::otel::layer(endpoint, service)` gives the layer and the guard.
- Without the feature the request and SQL spans still exist, for any `tracing` layer you add.

Health routes, for load balancers and orchestrators (`kervan::health`):

```rust
api.health("/health")                 // GET {prefix}/health/live and GET {prefix}/health/ready
    .check_search()                   // optional: the search engine answers
    .check_redis(redis.clone())       // optional (feature `redis`): Redis answers PING
    .check("mailer", mailer_reachable); // async fn(Arc<AppState>) -> Result<(), String>
```

- `live`: 200 `{"status":"ok"}` while the process runs (restart it when this fails).
- `ready`: 200 `{"status":"ok","checks":{"db":"ok",..}}` when the database answers `SELECT 1` and
  every check passes, each within 2 s; otherwise 503 with `"status":"unavailable"` and `failed`
  for the check. From the start of a shutdown: 503 `{"status":"stopping"}`.
- The answer names checks and says `ok` or `failed`, never the error text (logged as `warn`).
  `cache-control: no-store`.
- Outside `api.layer(..)` and middlewares, so a load balancer reaches them without credentials.
- One `api.health(..)`, a path like `/health`, `check_search()` only with a search engine, distinct
  check names (`db` is taken): `KERVAN-E101`. A route on the same path: `KERVAN-E030`.

`src/lib.rs`: every URL of the app starts at a line here. `build` runs every startup check and
reports all errors at once.

```rust golden=src/lib.rs#app
pub fn build(
    config: AppConfig,
    db: Database,
    state: AppState,
    search: Arc<dyn SearchEngine>,
) -> Result<BuiltApp<AppState>, BuildErrors> {
    let mut api = Api::new(config, db, state);
    api.prefix("/api");
    api.languages(["en", "tr"], "en"); // Accept-Language picks one; responses say which
    api.translate(translations::turkish); // Turkish text for error codes (src/translations.rs)
    api.cache_store(MemoryStore::new()) // in this process; `.cache(..)` endpoints keep answers here
        .cache_scopes(cache::PER_CALLER, [cache::PUBLIC]); // who shares an entry (src/cache.rs)
    api.search_engine_shared(search); // `.search(..)` endpoints ask it; `.sync_search(..)` keeps it in step

    auth::sessions(&mut api); // /api/auth/..: sign-in with a session cookie (src/auth.rs)
    auth::api_keys(&mut api); // /api/keys/..: API keys for scripts
    api.actor(auth::load_caller); // who is asking, once per request, for the policies (src/auth.rs)
    tables::users(&mut api); // /api/users
    tables::posts(&mut api); // /api/posts
    tables::user_posts(&mut api); // /api/users/{user_id}/posts
    tables::tags(&mut api); // /api/tags
    tables::post_tags(&mut api); // /api/posts/{post_id}/tags: links between posts and tags
    tables::post_notes(&mut api); // /api/posts/{post_id}/notes: rows of the shared notes table
    routes::health(&mut api); // /api/health
    routes::upload(&mut api); // /api/uploads
    auth::whoami(&mut api); // /api/whoami
    layers::http(&mut api); // CORS, security headers, compression, timeout, request ids (src/layers.rs)
    mcp::endpoints(&mut api); // /api/mcp/reader, /api/mcp/editor: routes as tools for models (src/mcp.rs)

    api.openapi("/openapi.json"); // generated from the endpoint lines; off unless asked
    api.openapi_base(json!({ "info": { "title": "Golden blog API", "version": "0.1.0" } }));
    api.docs_ui("/docs"); // /api/docs: Scalar API reference for the document
    if cfg!(debug_assertions) {
        api.inspector(Inspector::new()); // /_inspector: every request, its SQL and errors (never in release)
    }
    api.build()
}
```

- `api` is configured with statements: each method takes `&mut self`. `api.build()` consumes it.
- `api.prefix(..)` is a path like `"/api"` or `"/api/v1"` (else `KERVAN-E001`). It applies to
  every path the app serves: resources, custom routes, and the OpenAPI, docs and route list
  paths. There is no default: without it the paths start at `/`.
- There are no API versions. Every table is published by its `api.resource(..)` line.

`src/app.rs`, written once; hook signatures then have no generics (use `()` as the state if
you have no services). The other aliases follow, one per context type in "Slots and context types" in [hooks.md](hooks.md):

```rust golden=src/app.rs#app_state
/// Services shared by every request: `ctx.state.mailer`. A missing field is a compile error.
pub struct AppState {
    pub mailer: Arc<Mailer>,
    /// The bearer token `middlewares::require_admin` accepts (env `ADMIN_TOKEN`).
    pub admin_token: String,
    /// Sign-ups per client IP (`middlewares::limit_signups`). One value: its counters are shared.
    pub signup_limit: RateLimit,
    /// Where `routes::upload` writes files (env `UPLOAD_DIR`).
    pub upload_dir: PathBuf,
}

impl AppState {
    pub fn new(mailer: Arc<Mailer>, admin_token: String, upload_dir: PathBuf) -> Self {
        let signup_limit = RateLimit::new("signup", 20, Duration::from_secs(60));
        Self { mailer, admin_token, signup_limit, upload_dir }
    }
}

pub type Api = kervan::Api<AppState>;

// Middleware context, then hook contexts (one per slot).
pub type RequestCtx = kervan::RequestCtx<AppState>;
```

Endpoint types need no aliases: endpoint statements never name them, and presets take
`&mut impl WriteEndpoint` ("Builder methods" in [resources.md](resources.md)).

Global tower layers wrap the whole HTTP app, so they also run on 404s and custom routes. Add them
on `api`; the last `.layer(..)` sees the request first:

```rust golden=src/layers.rs#layers
/// Every layer of the app, in one place. Called from `build` (src/lib.rs). Read it bottom-up: a
/// request meets the last line first, and its response leaves through the first line last.
pub fn http(api: &mut Api) {
    security_headers(api); // headers on every answer
    api.layer(CompressionLayer::new()); // gzip or brotli, as the client's Accept-Encoding asks
    api.layer(TimeoutLayer::with_status_code(StatusCode::SERVICE_UNAVAILABLE, Duration::from_secs(10)));
    api.layer(cors()); // answers preflights before anything below runs
    access_log(api); // one line per request, with its id
    api.layer(PropagateRequestIdLayer::x_request_id()); // copies x-request-id to the response
    api.layer(SetRequestIdLayer::x_request_id(MakeRequestUuid)); // first: an id when none came
}
```

OpenAPI and a route list are generated from the endpoint statements when you ask for them (off by
default):

```rust
api.openapi("/openapi.json");                                        // OpenAPI 3.1 JSON
api.openapi_base(json!({ "info": { "title": "My API", "version": "1.0.0" } }));   // Kervan adds openapi + paths
api.docs_ui("/docs");                                                // Scalar API reference page
api.routes_endpoint("/routes");                                      // ["GET /api/users", ...]
```

What the document contains:

- **Request bodies.** Bodies list the fillable columns, typed from the schema, and JSON, form and multipart all take them.
  - Rules become JSON Schema keywords that accept the same values:
    - `min`/`max`/`between` become `minLength`, `minimum` or `minItems`, depending on the column type.
    - `email`, `uuid`, `url` and `date` become `format`.
    - `regex` and `alpha*` become `pattern`.
    - `in_list` becomes `enum`, and `not_in` becomes `not.enum`.
  - Every rule is also named in the field's description, so `custom`, `same` and `different` show up too.
  - `required` comes from `required()` rules; patch has no required fields.
  - With `reject_unknown()` the body gets `additionalProperties: false`.
  - The field description says when the server overwrites a field (timestamps, `touch`, the parent column).
- **Responses.** Responses are the table's columns minus the view's hidden ones, plus the opened includes: `has_one` is an object or `null`, `has_many` is an array, each in its own view.
  - Columns are `required` only when nothing can drop one: no `?fields=`, no view or app map, and no hook on the finished rows.
  - Numeric is written as a string and binary as a byte array.
- **Parameters.** Only the query features the endpoint opened are listed, with exactly what they allow:
  - `per_page` with its bounds.
  - `fields`, `sort` and flat `with` as comma-separated enum lists.
  - `q` with a JSON schema built from the allowed fields and operators.
  - `trashed`.
  - Path parameters are typed by their column, and `Accept-Language` is listed when the app has several languages.
- **Names.** Shapes live in `components/schemas` under names that describe them (`users.without_email`, `posts.with_author`, `users.insert.body`). The names do not change when routes move. Names in your `openapi_base` are never taken.
- **Written by hand.** Kervan cannot see inside your functions, so write what they mean next to them (`kervan::documentation`, all in the prelude):

```rust
// A middleware plus its documentation; it runs exactly like `require_admin`.
pub fn admin() -> DocumentedMiddleware<AppState> {
    DocumentedMiddleware::new(require_admin)
        .security(SecurityScheme::bearer("adminToken"))   // also basic, api_key_header/query/cookie, custom
        .responds(401, "The admin token is missing or wrong.")
}
pub fn signup_limit() -> DocumentedMiddleware<AppState> {
    DocumentedMiddleware::new(limit_signups).rate_limited()   // 429 + Retry-After, X-RateLimit-*
}
posts.delete().middleware(middlewares::admin());

// A custom route; without .doc(..) it is listed as `Custom endpoint (<handler>)`.
users.route(route::get("/stats/{day}")).handler(stats).doc(
    RouteDocument::new("Sign-up counts of one day")
        .path_param("day", Shape::json(json!({ "type": "integer" })))
        .query("verbose", "More detail.", Shape::json(json!({ "type": "boolean" })))
        .response(200, "The counts.", Shape::view(public_user()))      // or json, table, list, page
        .response(404, "No stats.", Shape::error()),                   // or validation_errors, empty
);

// A field a view map adds.
View::new(&users::TABLE).map(add_display_name).document_field("display_name", ColumnType::Text)
```

  - A plain middleware function still works; it just adds nothing to the document.
  - Each documented middleware's schemes are alternatives; several documented middlewares on one route all apply.
  - Build errors:
    - `KERVAN-E032`: one scheme name with two definitions, also against `openapi_base`.
    - `KERVAN-E033`: a `path_param` that is not in the path, a status outside 100–599, or a status documented twice.
    - `KERVAN-E034`: `document_field` names a column, or the same field twice.
  - The compiler cannot check that a map really adds a field, or that a handler really sends what its document says. Conformance tests catch that: the golden tests check real responses against the document.

The document is generated at build even without `api.openapi(path)`: `app.openapi()` returns it
and `cargo run -- kervan openapi` prints it (for client generators, or a CI diff of the API).
`npx kervan-client generate` writes TypeScript types from it for `kervan-client` ([client-js.md](client-js.md)).

`api.docs_ui("/docs")` serves an API reference page (Scalar) for that document. It needs
`api.openapi(..)`, otherwise build fails with `KERVAN-E031`. How the page is secured:
- Scalar is loaded from jsDelivr as one pinned file with its SRI hash; if the CDN serves
  other bytes, the browser refuses to run them.
- A strict Content-Security-Policy is sent with the page: only that script and one fixed
  inline script may run, and the page talks to your server only.
- Telemetry, the AI agent and the hosted-client button are off.
- The page is fixed HTML, built once at startup.

To upgrade Scalar, run `scripts/scalar-pin.sh <version>` and copy its output into
`crates/kervan/src/docs_ui.rs`.

Use layers for HTTP concerns (CORS, compression, timeouts, request ids). Use Kervan middlewares
("Middlewares" in [hooks.md](hooks.md)) for anything that needs `ctx.state`, the database or the route.

- Layers come from `tower-http`; `golden/src/layers.rs` has CORS (`CorsLayer` with a list of
  origins, never `permissive()` for an API with tokens or cookies), security headers
  (`SetResponseHeaderLayer::if_not_present`, what `helmet` does in Node), `CompressionLayer`,
  `TimeoutLayer::with_status_code`, request ids and a `TraceLayer` access log.
- Keep them in one `fn http(api: &mut Api)` called from `build`. The last `api.layer(..)` sees
  the request first, so add `SetRequestIdLayer` last.
- Uploads need no crate: see "Forms and validation" in [forms.md](forms.md) (file uploads) and `golden/src/routes.rs` (`upload`).

`AppConfig` fields: `host` (`"localhost"`), `port` (`3000`),
`powered_by_header` (`true`), `request_body_limit` (2 MiB, larger bodies get 413) and
`steps_header` (`false`; in development it adds `x-kervan-steps`), `upload_max_files` (10) and
`upload_max_file_size` (10 MiB), `shutdown_timeout` (30 s) and `client_ip` (`ClientIp::direct()`; behind a proxy or
Cloudflare see "Client address" in "Middlewares" in [hooks.md](hooks.md)).
