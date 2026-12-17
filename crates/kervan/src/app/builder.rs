use std::convert::Infallible;
use std::sync::Arc;

use axum::response::IntoResponse;
use tower::{Layer, Service};

use super::assemble::Assembly;
use super::built::{BuiltApp, Runtime};
use super::checks;
use super::config::AppConfig;
use super::conflicts::find_conflicts;
use super::layers::{LayerFn, layer_fn};
use super::resource::Resource;
use super::route::Route;
use crate::context::EndpointKind;
use crate::db::Database;
use crate::endpoints::EndpointDef;
use crate::error::{BuildError, BuildErrors, Halt};
use crate::http::Request;
use crate::i18n::Languages;
use crate::record::Record;
use crate::route::CustomRoute;
use crate::schema::Table;
use crate::view::RecordMap;

/// The application. `S` is your `AppState` (use `()` if you have none).
///
/// ```ignore
/// let mut api = Api::new(config, db, AppState { .. });
/// api.prefix("/api");
/// tables::users(&mut api);   // /api/users
/// api.build()                // all startup checks, all errors at once
/// ```
pub struct Api<S> {
    config: AppConfig,
    db: Database,
    state: S,
    prefix: Option<&'static str>,
    languages: Languages,
    maps: Vec<(Option<Vec<EndpointKind>>, RecordMap)>,
    resources: Vec<Resource<S>>,
    routes: Vec<CustomRoute<S>>,
    layers: Vec<LayerFn>,
    openapi: Option<&'static str>,
    openapi_base: Option<serde_json::Value>,
    docs_ui: Option<&'static str>,
    routes_endpoint: Option<&'static str>,
    cache: Option<crate::cache::CacheStore>,
    /// `cache_scopes(default, others)`: the default first.
    cache_scopes: Vec<crate::cache::CacheScope>,
    search: Option<crate::search::SearchRuntime>,
    translate: Option<std::sync::Arc<crate::i18n::Translate>>,
    inspector: Option<crate::inspector::Inspector>,
    /// `mcp_profiles(default, others)`: the default first.
    mcp_profiles: Vec<crate::mcp::McpProfile>,
    mcp_auth: Option<crate::mcp::McpAuth<S>>,
    mcp_origins: Vec<&'static str>,
    auths: Vec<crate::auth::AuthResource<S>>,
    /// `cursor_secret(..)`: the raw secret, checked by `build()`.
    cursor_secret: Option<String>,
    /// `etag_secret(..)`: the raw secret, checked by `build()`.
    etag_secret: Option<String>,
    /// `scope(table, f)`, one per table.
    scopes: Vec<crate::scope::PendingScope<S>>,
    /// `actor(f)`; a second call is `KERVAN-E112`.
    actors: Vec<crate::policy::PendingActor<S>>,
    /// `policy(p)`, one per table.
    policies: Vec<crate::policy::PendingPolicy<S>>,
    /// `health(path)`; a second call is `KERVAN-E101`.
    health: Option<crate::health::Health<S>>,
    health_twice: bool,
    /// `metrics(path)`; a second call is `KERVAN-E102`.
    metrics: Vec<crate::metrics::MetricsRoute<S>>,
}

impl<S: Send + Sync + 'static> Api<S> {
    pub fn new(config: AppConfig, db: Database, state: S) -> Self {
        Self {
            config,
            db,
            state,
            prefix: None,
            languages: Languages::default(),
            maps: Vec::new(),
            resources: Vec::new(),
            routes: Vec::new(),
            layers: Vec::new(),
            openapi: None,
            openapi_base: None,
            docs_ui: None,
            routes_endpoint: None,
            cache: None,
            cache_scopes: Vec::new(),
            search: None,
            cursor_secret: None,
            etag_secret: None,
            scopes: Vec::new(),
            actors: Vec::new(),
            policies: Vec::new(),
            health: None,
            health_twice: false,
            metrics: Vec::new(),
            translate: None,
            inspector: None,
            mcp_profiles: Vec::new(),
            mcp_auth: None,
            mcp_origins: Vec::new(),
            auths: Vec::new(),
        }
    }

    /// The start of every path the app serves: its resources, its custom routes, and the
    /// OpenAPI, docs and route list paths. A path like `"/api"` or `"/api/v1"` (else
    /// `KERVAN-E001`). Without it, paths start at `/`. Calling it again replaces the prefix.
    pub fn prefix(&mut self, prefix: &'static str) -> &mut Self {
        self.prefix = Some(prefix);
        self
    }

    /// Publishes `table` at `path`: `api.resource("users", &users::TABLE)` serves
    /// `{prefix}/users`. The path is written as is (no pluralizing or case changes). The
    /// resource has no routes until its endpoint methods add them:
    ///
    /// ```ignore
    /// let users = api.resource("users", &TABLE);
    /// users.paginate(PAGINATE_DEFAULTS);
    /// users.show();
    /// ```
    pub fn resource(&mut self, path: &'static str, table: &'static Table) -> &mut Resource<S> {
        self.resources.push(Resource::new(path, table));
        let last = self.resources.len() - 1;
        &mut self.resources[last]
    }

    /// An auth: its guard and, statement by statement, its routes under `{prefix}/{name}`
    /// (see `kervan::auth`):
    ///
    /// ```ignore
    /// let auth = api.auth("auth", guard);
    /// auth.users(USERS);
    /// auth.login();    // POST /api/auth/login
    /// ```
    ///
    /// Middlewares name it: `posts.insert().middleware(auth::required("auth"))`.
    pub fn auth(&mut self, name: &'static str, guard: crate::auth::Guard) -> &mut crate::auth::AuthResource<S> {
        self.auths.push(crate::auth::AuthResource::new(name, guard));
        let last = self.auths.len() - 1;
        &mut self.auths[last]
    }

    /// A custom route: `api.route(route::get("/health")).handler(health);` serves
    /// `{prefix}/health`.
    pub fn route(&mut self, route: CustomRoute<S>) -> &mut CustomRoute<S> {
        self.routes.push(route);
        let last = self.routes.len() - 1;
        &mut self.routes[last]
    }

    /// The languages of the app: the request language is chosen from `Accept-Language` among
    /// `supported`, else `default`, and responses carry `Content-Language`. Kervan writes its
    /// messages in English; a language other than English needs [`Api::translate`]
    /// (`KERVAN-E060`). Default: `["en"]`.
    pub fn languages(&mut self, supported: impl IntoIterator<Item = &'static str>, default: &'static str) -> &mut Self {
        self.languages = Languages::new(supported, default);
        self
    }

    /// Translates error messages: `f(code, params, language)` returns the text, or `None` for
    /// Kervan's English. Runs for every error message, system errors and validation alike, in
    /// the request language. A panic in `f` is not caught.
    ///
    /// ```ignore
    /// api.translate(|code, params, language| match (language, code) {
    ///     ("tr", "required") => Some(format!("{} alanı zorunludur.", params["field"].as_str()?)),
    ///     _ => None,
    /// });
    /// ```
    pub fn translate<F>(&mut self, f: F) -> &mut Self
    where
        F: Fn(&str, &serde_json::Map<String, serde_json::Value>, &str) -> Option<String> + Send + Sync + 'static,
    {
        self.translate = Some(std::sync::Arc::new(f));
        self
    }

    /// Runs `f` on every output row of every endpoint, after the view's maps and before its
    /// hidden columns are removed. Appends.
    pub fn map_records<F>(&mut self, f: F) -> &mut Self
    where
        F: Fn(Record, &Request) -> Result<Record, Halt> + Send + Sync + 'static,
    {
        self.maps.push((None, RecordMap::new(f)));
        self
    }

    /// Like `map_records`, only on the listed endpoint kinds.
    pub fn map_records_for<F>(&mut self, kinds: impl IntoIterator<Item = EndpointKind>, f: F) -> &mut Self
    where
        F: Fn(Record, &Request) -> Result<Record, Halt> + Send + Sync + 'static,
    {
        self.maps
            .push((Some(kinds.into_iter().collect()), RecordMap::new(f)));
        self
    }

    /// The store `.cache(..)` endpoints keep their responses in (replaces):
    /// `api.cache_store(MemoryStore::new());`. Without it, `.cache(..)` is a build error
    /// (`KERVAN-E040`).
    pub fn cache_store(&mut self, store: impl Into<crate::cache::CacheStore>) -> &mut Self {
        self.cache = Some(store.into());
        self
    }

    /// Who shares cached responses (replaces): the default scope of every `.cache(..)`, then
    /// the others an endpoint may pick with `Cache::ttl(..).scope(X)`. Required with
    /// `.cache(..)` (`KERVAN-E055`): a key never gets a header, cookie or address unless a scope
    /// names it.
    pub fn cache_scopes(
        &mut self,
        default: crate::cache::CacheScope,
        others: impl IntoIterator<Item = crate::cache::CacheScope>,
    ) -> &mut Self {
        self.cache_scopes = std::iter::once(default).chain(others).collect();
        self
    }

    /// Who is asking, as your app sees them: `f` builds your actor type (a member, an employee)
    /// from the request, once per request, after the middlewares. `Ok(None)` is a visitor;
    /// `Err` stops the request. Policies read it as `ctx.actor()`, hooks as
    /// `ctx.req.actor::<A>()`. One per app (`KERVAN-E112`). See [`crate::policy`].
    pub fn actor<A, F, Fut>(&mut self, f: F) -> &mut Self
    where
        A: Send + Sync + 'static,
        F: Fn(crate::policy::ActorCtx<S>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = crate::policy::ActorResult<A>> + Send + 'static,
    {
        self.actors.push(crate::policy::PendingActor::new(f));
        self
    }

    /// The write rules of a table (`Policy::new(&TABLE)`): every endpoint that inserts, changes
    /// or deletes its rows runs them, after the row is found and before the form is validated.
    /// One per table (`KERVAN-E113`). See [`crate::policy`].
    pub fn policy<A: Send + Sync + 'static>(&mut self, policy: crate::policy::Policy<S, A>) -> &mut Self {
        self.policies
            .push(crate::policy::PendingPolicy::new(policy));
        self
    }

    /// The row scope of `table`: an `async fn(ctx: ScopeCtx<S>) -> ScopeResult` that says which
    /// rows of the table a client may see. Kervan adds it to every query it makes for a client on
    /// that table: list, show, update, patch, delete, search, includes and parent checks. One per
    /// table (`KERVAN-E083`). Inserts are not touched (write that in a `before_insert` hook); an
    /// upsert on the table needs `.unscoped(why)` (`KERVAN-E084`). See [`crate::scope`].
    pub fn scope<F, Fut>(&mut self, table: &'static crate::schema::Table, f: F) -> &mut Self
    where
        F: Fn(crate::scope::ScopeCtx<S>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = crate::scope::ScopeResult> + Send + 'static,
    {
        self.scopes.push(crate::scope::PendingScope::new(table, f));
        self
    }

    /// The secret that signs the cursors of `cursor_paginate` endpoints (replaces). Every server
    /// process must use the same one; read it from the environment:
    /// `api.cursor_secret(&kervan::env::required("KERVAN_CURSOR_SECRET")?)`. At least 32 bytes
    /// (random, e.g. `openssl rand -hex 32`). Missing while a `cursor_paginate` endpoint exists,
    /// or too short: `KERVAN-E081`. A new secret makes the cursors clients hold a
    /// `400 page.cursor`; they start again from the first page.
    pub fn cursor_secret(&mut self, secret: &str) -> &mut Self {
        self.cursor_secret = Some(secret.to_string());
        self
    }

    /// The secret that keys the ETags of resources with `.version(..)` (replaces). Every server
    /// process must use the same one; read it from the environment:
    /// `api.etag_secret(&kervan::env::required("KERVAN_ETAG_SECRET")?)`. At least 32 bytes.
    /// Missing while a resource has `.version(..)`, or too short: `KERVAN-E106`. A new secret
    /// changes every ETag: clients holding an old one get a `412` and read the item again.
    pub fn etag_secret(&mut self, secret: &str) -> &mut Self {
        self.etag_secret = Some(secret.to_string());
        self
    }

    /// The search engine of `.search(..)` endpoints and `.sync_search(..)` (replaces):
    /// `api.search_engine(OpenSearch::connect(url)?)`. Without it, both are a build error
    /// (`KERVAN-E045`). Indexes are not created here: call `BuiltApp::ensure_search_indexes`
    /// or run `kervan search create`.
    pub fn search_engine(&mut self, engine: impl crate::search::SearchEngine) -> &mut Self {
        self.search = Some(crate::search::SearchRuntime::new(Arc::new(engine)));
        self
    }

    /// `search_engine` with an engine shared elsewhere (e.g. a test that also reads it).
    pub fn search_engine_shared(&mut self, engine: Arc<dyn crate::search::SearchEngine>) -> &mut Self {
        self.search = Some(crate::search::SearchRuntime::new(engine));
        self
    }

    /// A tower layer around the whole HTTP app (every request, 404s and custom routes included):
    /// `api.layer(tower_http::cors::CorsLayer::permissive());`. The last call runs first.
    pub fn layer<L>(&mut self, layer: L) -> &mut Self
    where
        L: Layer<axum::routing::Route> + Clone + Send + Sync + 'static,
        L::Service: Service<axum::extract::Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<axum::extract::Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<axum::extract::Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<axum::extract::Request>>::Future: Send + 'static,
    {
        self.layers.push(layer_fn(layer));
        self
    }

    /// Serves the OpenAPI 3.1 document at `{prefix}{path}` (e.g. `"/openapi.json"`), generated
    /// from the builders at build time. Only opened query features are documented. Off by default.
    pub fn openapi(&mut self, path: &'static str) -> &mut Self {
        self.openapi = Some(path);
        self
    }

    /// The start of the OpenAPI document (`info`, `servers`, `components`...); Kervan sets
    /// `openapi` and `paths` on top of it.
    pub fn openapi_base(&mut self, base: serde_json::Value) -> &mut Self {
        self.openapi_base = Some(base);
        self
    }

    /// Serves an API reference page (Scalar, from the jsDelivr CDN, pinned with its SRI hash) at
    /// `{prefix}{path}`, e.g. `"/docs"`, for the document of `.openapi(..)` (required: `KERVAN-E031`).
    /// Off by default. See `kervan::docs_ui` for what keeps the page safe.
    pub fn docs_ui(&mut self, path: &'static str) -> &mut Self {
        self.docs_ui = Some(path);
        self
    }

    /// `GET {prefix}{path}` answers the app's metrics in the Prometheus text format (see
    /// `kervan::metrics`). Guard it with `.middleware(..)`, or say why it may be open with
    /// `.public("why")`; neither is `KERVAN-E102`.
    pub fn metrics(&mut self, path: &'static str) -> &mut crate::metrics::MetricsRoute<S> {
        self.metrics.push(crate::metrics::MetricsRoute::new(path));
        let last = self.metrics.len() - 1;
        &mut self.metrics[last]
    }

    /// Health routes for load balancers: `GET {prefix}{path}/live` answers 200 while the process
    /// runs; `GET {prefix}{path}/ready` answers 200 when the database (and every check you add)
    /// answers, 503 otherwise and from the start of a shutdown. They sit outside `layer(..)`
    /// and middlewares. See `kervan::health`.
    pub fn health(&mut self, path: &'static str) -> &mut crate::health::Health<S> {
        if self.health.is_some() {
            self.health_twice = true;
        }
        self.health.insert(crate::health::Health::new(path))
    }

    /// Records every request (request and response, steps, SQL, logs, errors) in memory and
    /// serves them at `/_inspector`, for development: `api.inspector(Inspector::new());`.
    /// A release build or `KERVAN_ENV=production` is a build error (`KERVAN-E061`). See
    /// `kervan::inspector`.
    pub fn inspector(&mut self, inspector: crate::inspector::Inspector) -> &mut Self {
        self.inspector = Some(inspector);
        self
    }

    /// The MCP endpoints (replaces): each profile is served at `{prefix}/mcp/{name}` and offers
    /// routes as tools. `default` offers the routes whose `.mcp(..)` names no profile. See
    /// `kervan::mcp`.
    ///
    /// ```ignore
    /// api.mcp_profiles(mcp::RESTRICTED, [STAFF]);
    /// ```
    pub fn mcp_profiles(
        &mut self,
        default: crate::mcp::McpProfile,
        others: impl IntoIterator<Item = crate::mcp::McpProfile>,
    ) -> &mut Self {
        self.mcp_profiles = std::iter::once(default).chain(others).collect();
        self
    }

    /// OAuth bearer tokens on every MCP endpoint (replaces). Without it the endpoints take no
    /// token of their own: the `Authorization` header (and every other caller header) reaches the
    /// route as sent, and the route's middlewares decide. See `McpAuth`.
    pub fn mcp_auth(&mut self, auth: crate::mcp::McpAuth<S>) -> &mut Self {
        self.mcp_auth = Some(auth);
        self
    }

    /// Browser origins allowed to call the MCP endpoints, e.g. `"https://app.example.com"`
    /// (replaces). A request with any other `Origin` header is `403` (DNS rebinding); MCP
    /// clients that are not browsers send none. Default: none.
    pub fn mcp_origins(&mut self, origins: impl IntoIterator<Item = &'static str>) -> &mut Self {
        self.mcp_origins = origins.into_iter().collect();
        self
    }

    /// Serves `["GET /api/users", ...]` at `{prefix}{path}`. Off by default.
    pub fn routes_endpoint(&mut self, path: &'static str) -> &mut Self {
        self.routes_endpoint = Some(path);
        self
    }

    /// Checks the whole configuration and builds the route table. Returns every problem at once.
    pub fn build(self) -> Result<BuiltApp<S>, BuildErrors> {
        let prefix = self.prefix.unwrap_or("");
        let state = Arc::new(self.state);
        let mut errors_early = super::scope_checks::duplicates(&self.scopes);
        let scopes = crate::scope::Scopes::bind(self.scopes, &state);
        errors_early.extend(super::policy_checks::setup(&self.actors, &self.policies));
        let policies = crate::policy::Policies::bind(self.policies, &state);
        let actor = self
            .actors
            .into_iter()
            .next()
            .map(|a| a.bind(Arc::clone(&state)));
        let mut assembly = Assembly {
            prefix,
            languages: self.languages,
            maps: self.maps,
            secrets: self
                .auths
                .iter()
                .filter_map(|a| a.users.map(|u| u.password))
                .collect(),
            sqlite: matches!(self.db, Database::Sqlite(_)),
            postgres: matches!(self.db, Database::Postgres(_)),
            soft_deletes: self
                .resources
                .iter()
                .filter_map(|r| r.soft_delete.map(|c| (r.table.name, c)))
                .collect(),
            etag_key: super::version_checks::EtagKey::new(self.etag_secret.as_deref()),
            errors: Vec::new(),
            routes: Vec::new(),
        };
        if let Some(prefix) = self.prefix {
            assembly.errors.extend(checks::prefix(prefix));
        }
        assembly
            .errors
            .extend(checks::languages("app", &assembly.languages, self.translate.is_some()));
        for resource in self.resources {
            assembly.resource(resource);
        }
        for route in self.routes {
            assembly.custom(route);
        }
        assembly.errors.extend(metrics_checks(&self.metrics));
        for metrics in self.metrics {
            let handler = crate::metrics::MetricsHandler { db: self.db.clone(), search: self.search.clone() };
            assembly.custom(CustomRoute::kervan_guarded(metrics.path, Arc::new(handler), metrics.middleware));
        }
        let (auths, auth_routes) = crate::auth::assemble(self.auths, prefix, &mut assembly.errors);
        for (route, relative) in auth_routes {
            assembly.custom_at(route, relative);
        }
        // Before the document is made: it documents the 403 of a policy and the `_can` of `.can(..)`.
        let policy_errors = super::policy_checks::routes(&mut assembly.routes, &policies);
        assembly.errors.extend(policy_errors);
        // Before the document is made: a connected auth middleware documents its guards.
        let connected = crate::auth::connect(
            assembly.routes.iter().flat_map(|r| {
                let at = format!("{} {}", r.method, r.path);
                r.middleware
                    .auth_bindings()
                    .into_iter()
                    .map(move |b| (at.clone(), b))
            }),
            &auths,
        );
        assembly.errors.extend(connected);
        // Always generated (once, here), so `kervan openapi` can print it without serving it.
        let openapi = crate::openapi::document(&assembly.routes, self.openapi_base.as_ref());
        if let Some(path) = self.openapi {
            assembly.custom(CustomRoute::kervan_json(path, "kervan::openapi", openapi.clone()));
        }
        match (self.docs_ui, self.openapi) {
            (Some(docs), Some(document)) => {
                let title = openapi["info"]["title"].as_str().unwrap_or("API Reference");
                let html = crate::docs_ui::page(&format!("{prefix}{document}"), title);
                assembly.custom(CustomRoute::kervan_html(docs, "kervan::docs_ui", html, crate::docs_ui::headers()));
            }
            (Some(docs), None) => assembly.errors.push(BuildError::new(
                "KERVAN-E031",
                docs,
                "docs_ui shows the OpenAPI document, but the document is not served.",
                "add `api.openapi(\"/openapi.json\");`.",
            )),
            _ => {}
        }
        if let Some(path) = self.routes_endpoint {
            let mut list: Vec<String> = assembly
                .routes
                .iter()
                .map(|r| format!("{} {}", r.method, r.path))
                .collect();
            list.push(format!("GET {prefix}{path}"));
            assembly.custom(CustomRoute::kervan_json(path, "kervan::routes", serde_json::json!(list)));
        }

        let Assembly { mut errors, mut routes, .. } = assembly;
        errors.append(&mut errors_early);
        errors.extend(super::scope_checks::routes(&mut routes, &scopes));
        errors.extend(super::checks::cache_scopes(&self.cache_scopes));
        errors.extend(self.config.client_ip.check());
        errors.extend(document_checks(&routes, self.openapi_base.as_ref()));
        for route in &routes {
            let at = format!("{} {}", route.method, route.path);
            errors.extend(super::checks::cache(&at, route.endpoint.cache(), self.cache.as_ref()));
            errors.extend(super::checks::cache_scope(&at, route.endpoint.cache(), &self.cache_scopes));
        }
        // Every cached endpoint names its scope from here on (`--explain` shows it).
        if let Some(default) = self.cache_scopes.first() {
            for route in &mut routes {
                if let Some(cache) = route.endpoint.cache_mut() {
                    cache.scope.get_or_insert(*default);
                }
            }
        }
        errors.extend(super::scope_checks::cache(&routes, &scopes));
        errors.extend(cursor_key(&mut routes, self.cursor_secret.as_deref()));
        errors.extend(super::checks::invalidation(&routes, self.cache.is_some()));
        errors.extend(super::search_checks::search(&routes, self.search.is_some()));
        if self.inspector.is_some() {
            let paths: Vec<String> = routes.iter().map(|r| r.path.clone()).collect();
            errors.extend(crate::inspector::checks(&paths));
        }
        let mcp =
            mcp_server(&routes, &openapi, prefix, self.mcp_profiles, self.mcp_auth, self.mcp_origins, &mut errors);
        let mut pairs: Vec<(String, String)> = routes
            .iter()
            .map(|r| (r.method.to_string(), r.path.clone()))
            .collect();
        if let Some((endpoints, auth, ..)) = &mcp {
            pairs.extend(crate::mcp::server::paths(endpoints, auth.is_some()));
        }
        errors.extend(health_checks(self.health.as_ref(), self.health_twice, self.search.is_some()));
        if let Some(health) = &self.health {
            pairs.extend(crate::health::paths(prefix, health.path).map(|p| ("GET".to_string(), p)));
        }
        for problem in find_conflicts(&pairs) {
            errors.push(BuildError::new(
                "KERVAN-E030",
                "routes",
                problem,
                "remove the duplicate endpoint or change its resource path / id_param.",
            ));
        }

        if !errors.is_empty() {
            return Err(BuildErrors(errors));
        }
        let mcp = mcp.map(|(endpoints, auth, origins, server_info)| {
            Arc::new(crate::mcp::server::Server {
                endpoints,
                auth,
                origins,
                server_info,
                state: Arc::clone(&state),
                body_limit: self.config.request_body_limit,
            })
        });
        let runtime = Runtime {
            db: self.db,
            state,
            config: self.config,
            layers: self.layers,
            cache: self.cache,
            search: self.search,
            translate: self.translate,
            inspector: self.inspector.as_ref().map(crate::inspector::Runtime::new),
            stopping: std::sync::atomic::AtomicBool::new(false),
            health: self.health.map(|h| (Arc::new(h), prefix.to_string())),
            actor,
        };
        if let Some(search) = &runtime.search {
            search.set_database(runtime.db.clone());
        }
        Ok(BuiltApp::new(routes, runtime, openapi, mcp))
    }
}

/// KERVAN-E102: one `api.metrics(..)`, guarded by a middleware or `.public(reason)` (not both,
/// and the reason not empty).
fn metrics_checks<S: Send + Sync + 'static>(metrics: &[crate::metrics::MetricsRoute<S>]) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let mut push = |message: String, fix: &str| errors.push(BuildError::new("KERVAN-E102", "metrics", message, fix));
    if metrics.len() > 1 {
        push("api.metrics(..) is called more than once.".into(), "keep one api.metrics(..).");
    }
    for m in metrics {
        let guarded = !m.middleware.is_empty();
        match (guarded, m.public) {
            (false, None) => push(
                format!("api.metrics(\"{}\") is open to anyone: it shows your routes and traffic.", m.path),
                "add .middleware(f) that checks the scraper's credentials, or .public(\"why\").",
            ),
            (true, Some(_)) => {
                push(format!("api.metrics(\"{}\") has a middleware and .public(..).", m.path), "keep one of them.")
            }
            (false, Some(why)) if why.trim().is_empty() => push(
                format!("api.metrics(\"{}\").public(..) has no reason.", m.path),
                "write why it may be open, e.g. .public(\"internal network only\").",
            ),
            _ => {}
        }
    }
    errors
}

/// KERVAN-E101: one `api.health(..)`, a path like `/health`, `check_search()` only with a search
/// engine, check names that differ (and are not `db`).
fn health_checks<S>(health: Option<&crate::health::Health<S>>, twice: bool, has_search: bool) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let mut push = |message: String, fix: &str| errors.push(BuildError::new("KERVAN-E101", "health", message, fix));
    if twice {
        push("api.health(..) is called more than once.".into(), "keep one api.health(..) and chain its checks.");
    }
    let Some(health) = health else { return errors };
    let path = health.path;
    if !path.starts_with('/') || path.ends_with('/') || path.contains('{') {
        push(
            format!("api.health(\"{path}\"): the path must start with `/`, not end with one, and have no parameters."),
            "write e.g. api.health(\"/health\").",
        );
    }
    let mut names = vec!["db"];
    for check in &health.checks {
        let name = check.name();
        if matches!(check, crate::health::Check::Search) && !has_search {
            push(
                "check_search() without a search engine.".into(),
                "add api.search_engine(..) or remove check_search().",
            );
        }
        if names.contains(&name) {
            push(
                format!("the readiness check `{name}` is listed twice (`db` is always checked)."),
                "give each check its own name.",
            );
        }
        names.push(name);
    }
    errors
}

/// KERVAN-E081: gives every cursor_paginate endpoint the key of `Api::cursor_secret`, which must
/// be set and at least 32 bytes when there is one.
fn cursor_key<S>(routes: &mut [Route<S>], secret: Option<&str>) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let key = secret.map(crate::query::cursor::derive_key);
    for route in routes.iter_mut() {
        let crate::endpoints::EndpointDef::CursorPaginate(e) = &mut route.endpoint else { continue };
        let at = format!("{} {}", route.method, route.path);
        match secret {
            None => errors.push(BuildError::new(
                "KERVAN-E081",
                at,
                "cursor_paginate signs its cursors, but the app has no cursor secret.",
                "add `api.cursor_secret(&kervan::env::required(\"KERVAN_CURSOR_SECRET\")?);` (at least 32 random bytes, e.g. `openssl rand -hex 32`).",
            )),
            Some(s) if s.len() < 32 => errors.push(BuildError::new(
                "KERVAN-E081",
                at,
                format!("the cursor secret has {} bytes; it needs at least 32.", s.len()),
                "use a longer random secret, e.g. `openssl rand -hex 32`.",
            )),
            Some(_) => e.key = key,
        }
    }
    errors
}

/// The MCP endpoints, auth, origins and server info, when the app has profiles.
type McpParts<S> =
    (Vec<crate::mcp::catalog::Endpoint>, Option<crate::mcp::McpAuth<S>>, Vec<&'static str>, serde_json::Value);

fn mcp_server<S: Send + Sync + 'static>(
    routes: &[Route<S>],
    openapi: &serde_json::Value,
    prefix: &str,
    profiles: Vec<crate::mcp::McpProfile>,
    auth: Option<crate::mcp::McpAuth<S>>,
    origins: Vec<&'static str>,
    errors: &mut Vec<BuildError>,
) -> Option<McpParts<S>> {
    let (endpoints, problems) = crate::mcp::catalog::build(routes, openapi, &profiles, prefix, auth.is_some());
    errors.extend(problems);
    if let Some(auth) = &auth {
        if profiles.is_empty() {
            errors.push(crate::mcp::catalog::e065(
                "mcp_auth",
                "`mcp_auth(..)` without `mcp_profiles(..)`: there is no MCP endpoint.",
            ));
        }
        for problem in auth.problems() {
            errors.push(crate::mcp::catalog::e065("mcp_auth", problem));
        }
    }
    if profiles.is_empty() {
        return None;
    }
    let text = |key: &str, default: &str| openapi["info"][key].as_str().unwrap_or(default).to_string();
    let info = serde_json::json!({ "name": text("title", "Kervan API"), "version": text("version", "0.0.0") });
    Some((endpoints, auth, origins, info))
}
/// KERVAN-E032 and KERVAN-E033: the documentation written by hand fits the routes.
fn document_checks<S: 'static>(routes: &[Route<S>], base: Option<&serde_json::Value>) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for route in routes {
        if let EndpointDef::Custom(custom) = &route.endpoint
            && let Some(doc) = &custom.doc
        {
            let at = format!("{} {}", route.method, route.path);
            errors.extend(super::doc_checks::route_document(&at, &route.path, doc));
        }
    }
    let used = crate::openapi::schemes(routes.iter().flat_map(|r| r.middleware.documentation()));
    errors.extend(super::doc_checks::security_schemes(&used, base));
    errors
}
