use std::sync::Arc;

use super::axum_glue;
use super::cli;
use super::config::AppConfig;
use super::explain::{self, RouteInfo};
use super::route::Route;
use crate::db::Database;
use crate::error::Error;

/// What every request of a built app shares.
pub(crate) struct Runtime<S> {
    pub db: Database,
    pub state: Arc<S>,
    pub config: AppConfig,
    /// `Api::layer(..)` calls, in order.
    pub layers: Vec<super::layers::LayerFn>,
    /// `Api::cache_store(..)`.
    pub cache: Option<crate::cache::CacheStore>,
    /// `Api::search_engine(..)`.
    pub search: Option<crate::search::SearchRuntime>,
    /// `Api::translate(..)`.
    pub translate: Option<std::sync::Arc<crate::i18n::Translate>>,
    /// `Api::inspector(..)`.
    pub inspector: Option<Arc<crate::inspector::Runtime>>,
    /// Set when a shutdown starts; readiness answers 503 from then on.
    pub stopping: std::sync::atomic::AtomicBool,
    /// `Api::health(..)` and the prefix it lives under.
    pub health: Option<(Arc<crate::health::Health<S>>, String)>,
    /// `Api::actor(..)`.
    pub actor: Option<crate::policy::ActorLoader>,
}

/// A checked application. Serve it, print its routes, or test it.
pub struct BuiltApp<S> {
    routes: Vec<Arc<Route<S>>>,
    runtime: Arc<Runtime<S>>,
    openapi: serde_json::Value,
    mcp: Option<Arc<crate::mcp::server::Server<S>>>,
}

impl<S: Send + Sync + 'static> BuiltApp<S> {
    pub(crate) fn new(
        routes: Vec<Route<S>>,
        runtime: Runtime<S>,
        openapi: serde_json::Value,
        mcp: Option<Arc<crate::mcp::server::Server<S>>>,
    ) -> Self {
        let app = Self { routes: routes.into_iter().map(Arc::new).collect(), runtime: Arc::new(runtime), openapi, mcp };
        if let Some(inspector) = &app.runtime.inspector {
            let explain = app
                .routes()
                .into_iter()
                .map(|r| (format!("{} {}", r.method, r.path), r.explain()))
                .collect();
            let _ = inspector.explain.set(explain);
        }
        app
    }

    /// The OpenAPI 3.1 document of the app's routes (with `Api::openapi_base`), generated at
    /// build whether or not `Api::openapi(path)` serves it. `cargo run -- kervan openapi` prints it.
    pub fn openapi(&self) -> &serde_json::Value {
        &self.openapi
    }

    /// Every route with the steps it runs on success (what `kervan routes --explain` prints).
    pub fn routes(&self) -> Vec<RouteInfo> {
        self.routes.iter().map(|r| explain::route_info(r)).collect()
    }

    /// The `--explain` text of one route, e.g. `explain("PUT", "/api/users/{id}")`.
    pub fn explain(&self, method: &str, path: &str) -> Option<String> {
        self.routes()
            .into_iter()
            .find(|r| r.method == method && r.path == path)
            .map(|r| r.explain())
    }

    /// The axum router (for embedding into a larger axum app, or for tests).
    pub fn router(&self) -> axum::Router {
        axum_glue::router(&self.routes, &self.runtime, self.mcp.as_ref())
    }

    /// Every MCP profile and its tools (what `kervan mcp tools` prints).
    pub fn mcp_tools(&self) -> String {
        self.mcp
            .as_ref()
            .map(|m| m.describe())
            .unwrap_or_else(|| "no MCP profiles (Api::mcp_profiles)".into())
    }

    /// `kervan mcp tools | kervan mcp serve <profile>`.
    async fn mcp_command(&self, args: &[String]) -> Result<Option<String>, Error> {
        const USAGE: &str = "usage: kervan mcp tools | kervan mcp serve <profile>";
        match args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["tools"] => Ok(Some(self.mcp_tools())),
            ["serve", profile] => {
                let mcp = self
                    .mcp
                    .as_ref()
                    .ok_or_else(|| Error::Config("the app has no MCP profiles (Api::mcp_profiles)".into()))?;
                let inner = axum_glue::inner_router(&self.routes, &self.runtime);
                mcp.stdio(profile, inner).await.map_err(Error::Config)?;
                Ok(None)
            }
            _ => Err(Error::Config(USAGE.to_string())),
        }
    }

    /// An in-process HTTP client for integration tests (no port is opened).
    pub fn test_client(&self) -> crate::testing::TestClient {
        crate::testing::TestClient::new(self)
    }

    pub fn config(&self) -> &AppConfig {
        &self.runtime.config
    }

    /// The search indexes the app's endpoints use (`.search(..)`, `.sync_search(..)`), once each.
    pub fn search_indexes(&self) -> Vec<crate::search::SearchIndex> {
        let mut out: Vec<crate::search::SearchIndex> = Vec::new();
        for route in &self.routes {
            let used = match &route.endpoint {
                crate::endpoints::EndpointDef::Search(e) => vec![e.index],
                other => other.search_sync().to_vec(),
            };
            for index in used {
                if !out.iter().any(|i| i.name == index.name) {
                    out.push(index);
                }
            }
        }
        out
    }

    fn search_runtime(&self) -> Result<&crate::search::SearchRuntime, Error> {
        self.runtime
            .search
            .as_ref()
            .ok_or_else(|| Error::Config("the app has no search engine (Api::search_engine)".into()))
    }

    /// Creates every search index the app uses that does not exist yet (existing ones are left
    /// as they are). Kervan never does this by itself: call it in `main` or run
    /// `cargo run -- kervan search create`.
    pub async fn ensure_search_indexes(&self) -> Result<(), Error> {
        crate::search::manage::create(self.search_runtime()?, &self.search_indexes())
            .await
            .map_err(|e| Error::Config(e.to_string()))
    }

    /// Rebuilds index `name` from the database and swaps it in; returns the documents written.
    /// `cargo run -- kervan search reindex <name>`.
    pub async fn reindex_search(&self, name: &str) -> Result<u64, Error> {
        let index = self
            .search_indexes()
            .into_iter()
            .find(|i| i.name == name)
            .ok_or_else(|| Error::Config(format!("no search index `{name}` (the app uses: {})", self.index_names())))?;
        let db = crate::db::Db::new(self.runtime.db.clone());
        crate::search::manage::reindex(self.search_runtime()?, &db, &index)
            .await
            .map_err(|e| Error::Config(e.to_string()))
    }

    /// Differences between the index definitions and the engine (empty: they match).
    /// `cargo run -- kervan search check` exits with an error when there are any (for CI).
    pub async fn check_search_indexes(&self) -> Result<Vec<String>, Error> {
        crate::search::manage::check(self.search_runtime()?, &self.search_indexes())
            .await
            .map_err(|e| Error::Config(e.to_string()))
    }

    /// Waits until every queued search sync was sent (or given up). For tests: a search right
    /// after a write may not see it before this returns.
    pub async fn search_settled(&self) {
        if let Some(search) = &self.runtime.search {
            search.settled().await;
        }
    }

    fn index_names(&self) -> String {
        let names: Vec<&str> = self.search_indexes().iter().map(|i| i.name).collect();
        if names.is_empty() { "none".into() } else { names.join(", ") }
    }

    /// `kervan search create | reindex <name> | check`.
    async fn search_command(&self, args: &[String]) -> Result<String, Error> {
        const USAGE: &str = "usage: kervan search create | kervan search reindex <name> | kervan search check";
        match args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["create"] => {
                self.ensure_search_indexes().await?;
                Ok(format!("search indexes ready: {}", self.index_names()))
            }
            ["reindex", name] => {
                let written = self.reindex_search(name).await?;
                Ok(format!("{name}: {written} documents indexed"))
            }
            ["check"] => match self.check_search_indexes().await?.as_slice() {
                [] => Ok(format!("search indexes match: {}", self.index_names())),
                problems => Err(Error::Config(problems.join("\n"))),
            },
            _ => Err(Error::Config(USAGE.to_string())),
        }
    }

    /// Listens on `host:port` and serves until SIGTERM or Ctrl-C, then shuts down gracefully
    /// (see `serve_until`).
    pub async fn serve(self) -> Result<(), Error> {
        self.serve_until(super::shutdown::signal()).await
    }

    /// Listens on `host:port` and serves until `shutdown` completes. Then it takes no new
    /// connections, waits for the running requests, events and search syncs (together at most
    /// `AppConfig::shutdown_timeout`), logs what it had to leave, closes the pool and returns.
    /// Return from `main` then: work still running after the timeout ends with the process.
    pub async fn serve_until(
        self,
        shutdown: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Result<(), Error> {
        let address = format!("{}:{}", self.runtime.config.host, self.runtime.config.port);
        let listener = tokio::net::TcpListener::bind(&address).await.map_err(|e| {
            let hint = match e.kind() {
                std::io::ErrorKind::AddrInUse => {
                    " Another program is using this port. Stop it, or choose another port (AppConfig::port, e.g. APP_PORT=3001)."
                }
                _ => "",
            };
            Error::Config(format!("cannot listen on {address}: {e}.{hint}"))
        })?;
        // Printed regardless of the log level, so a started server is always visible.
        eprintln!("Kervan listens on http://{address}");
        if self.runtime.inspector.is_some() {
            eprintln!("Inspector: http://{address}{}", crate::inspector::PATH);
        }
        // Development only: the project's copy of the guide for agents should match this crate.
        if cfg!(debug_assertions)
            && let Some(warning) = crate::guide::stale_warning(std::path::Path::new("LLM.md"), crate::guide::VERSION)
        {
            eprintln!("warning: {warning}");
        }
        for route in self.routes() {
            tracing::info!(target: "kervan", "{} {}", route.method, route.path);
        }
        // With the peer address, so `ctx.req.client_ip()` (and rate limits by IP) work.
        let service = self
            .router()
            .into_make_service_with_connect_info::<std::net::SocketAddr>();
        let runtime = Arc::clone(&self.runtime);
        #[cfg(feature = "otel")]
        crate::otel::observe(runtime.db.clone(), runtime.search.clone());
        super::shutdown::serve(listener, service, shutdown, &runtime).await
    }

    /// `cargo run -- kervan mcp tools` lists the MCP tools and `cargo run -- kervan mcp serve
    /// <profile>` serves one profile over stdio (for local MCP clients).
    /// `cargo run -- kervan routes [--explain "<METHOD> <path>"] [--json]` prints routes and
    /// `cargo run -- kervan openapi` the OpenAPI document, `cargo run -- kervan search ..` manages the
    /// search indexes, `cargo run -- kervan inspect [last | last-error | <id>]` prints an entry of
    /// the running app's inspector, then exits; any other invocation serves.
    pub async fn run(self) -> Result<(), Error> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        self.run_args(&args).await
    }

    /// [`run`](Self::run) with the arguments given.
    pub(crate) async fn run_args(self, args: &[String]) -> Result<(), Error> {
        if args.first().map(String::as_str) == Some("kervan") && args.get(1).map(String::as_str) == Some("search") {
            println!("{}", self.search_command(&args[2..]).await?);
            return Ok(());
        }
        if args.first().map(String::as_str) == Some("kervan") && args.get(1).map(String::as_str) == Some("mcp") {
            if let Some(text) = self.mcp_command(&args[2..]).await? {
                println!("{text}");
            }
            return Ok(());
        }
        if args.first().map(String::as_str) == Some("kervan") && args.get(1).map(String::as_str) == Some("inspect") {
            let config = &self.runtime.config;
            let text = crate::inspector::client::run(&config.host, config.port, &args[2..])
                .await
                .map_err(Error::Config)?;
            println!("{}", text.trim_end());
            return Ok(());
        }
        if args.first().map(String::as_str) == Some("kervan") {
            let output = cli::run(&self.routes(), &self.openapi, &args[1..]).map_err(Error::Config)?;
            println!("{output}");
            return Ok(());
        }
        self.serve().await
    }
}
