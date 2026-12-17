//! Metrics in the Prometheus text format: `api.metrics("/metrics").middleware(admin_only)`.
//!
//! Counters belong to the process (one process serves one app): requests per route template,
//! method and status, request durations, the database pool, cache hits and misses, the search
//! queue and events. Labels hold the route template (`/api/users/{id}`), never the raw path, so
//! their number stays bounded; a request that matched no route counts as `route="unmatched"`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::context::RequestCtx;
use crate::db::Database;
use crate::error::Halt;
use crate::hooks::{BoxFuture, Hook, Slot};
use crate::http::Response;
use crate::route::RouteHandler;

/// Upper bounds of the request duration buckets, in seconds.
pub const BUCKETS: [f64; 11] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0];

/// The label of requests that matched no route.
pub const UNMATCHED: &str = "unmatched";

#[derive(Default)]
struct RouteStats {
    by_status: BTreeMap<u16, u64>,
    /// Not cumulative; summed when rendered.
    buckets: [u64; BUCKETS.len()],
    sum: f64,
    count: u64,
}

static ROUTES: Mutex<BTreeMap<(String, String), RouteStats>> = Mutex::new(BTreeMap::new());
static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);
static CACHE_ERRORS: AtomicU64 = AtomicU64::new(0);
static EVENTS_FAILED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn record_request(route: &str, method: &str, status: u16, seconds: f64) {
    #[cfg(feature = "otel")]
    crate::otel::record_request(route, method, status, seconds);
    let mut routes = ROUTES.lock().unwrap_or_else(|p| p.into_inner());
    let stats = routes
        .entry((route.to_string(), method.to_string()))
        .or_default();
    *stats.by_status.entry(status).or_default() += 1;
    if let Some(i) = BUCKETS.iter().position(|b| seconds <= *b) {
        stats.buckets[i] += 1;
    }
    stats.sum += seconds;
    stats.count += 1;
}

pub(crate) fn cache_hit() {
    CACHE_HITS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn cache_miss() {
    CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn cache_error() {
    CACHE_ERRORS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn event_failed() {
    EVENTS_FAILED.fetch_add(1, Ordering::Relaxed);
}

/// One sample of every metric, for the Prometheus endpoint and the OTLP exporter.
pub(crate) struct Snapshot {
    /// `(route, method, status, count)`.
    pub requests: Vec<(String, String, u16, u64)>,
    /// `(route, method, cumulative bucket counts, sum, count)`.
    pub durations: Vec<(String, String, [u64; BUCKETS.len()], f64, u64)>,
    pub pool_size: u64,
    pub pool_idle: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub cache_errors: u64,
    pub search_queue: u64,
    pub events_running: u64,
    pub events_failed: u64,
}

pub(crate) fn snapshot(db: &Database, search: Option<&crate::search::SearchRuntime>) -> Snapshot {
    let mut requests = Vec::new();
    let mut durations = Vec::new();
    {
        let routes = ROUTES.lock().unwrap_or_else(|p| p.into_inner());
        for ((route, method), stats) in routes.iter() {
            for (status, count) in &stats.by_status {
                requests.push((route.clone(), method.clone(), *status, *count));
            }
            let mut cumulative = [0; BUCKETS.len()];
            let mut running = 0;
            for (i, n) in stats.buckets.iter().enumerate() {
                running += n;
                cumulative[i] = running;
            }
            durations.push((route.clone(), method.clone(), cumulative, stats.sum, stats.count));
        }
    }
    let (pool_size, pool_idle) = db.pool_stats();
    Snapshot {
        requests,
        durations,
        pool_size: u64::from(pool_size),
        pool_idle: pool_idle as u64,
        cache_hits: CACHE_HITS.load(Ordering::Relaxed),
        cache_misses: CACHE_MISSES.load(Ordering::Relaxed),
        cache_errors: CACHE_ERRORS.load(Ordering::Relaxed),
        search_queue: search.map_or(0, |s| s.pending() as u64),
        events_running: crate::hooks::event::running() as u64,
        events_failed: EVENTS_FAILED.load(Ordering::Relaxed),
    }
}

/// The Prometheus text exposition format (version 0.0.4).
pub(crate) fn render(s: &Snapshot) -> String {
    let mut out = String::new();
    let head = |out: &mut String, name: &str, kind: &str, help: &str| {
        let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} {kind}");
    };
    head(&mut out, "kervan_requests_total", "counter", "HTTP requests by route template, method and status.");
    for (route, method, status, count) in &s.requests {
        let _ = writeln!(
            out,
            "kervan_requests_total{{route=\"{}\",method=\"{}\",status=\"{status}\"}} {count}",
            escape(route),
            escape(method)
        );
    }
    head(&mut out, "kervan_request_seconds", "histogram", "HTTP request duration by route template and method.");
    for (route, method, cumulative, sum, count) in &s.durations {
        let labels = format!("route=\"{}\",method=\"{}\"", escape(route), escape(method));
        for (bound, n) in BUCKETS.iter().zip(cumulative) {
            let _ = writeln!(out, "kervan_request_seconds_bucket{{{labels},le=\"{bound}\"}} {n}");
        }
        let _ = writeln!(out, "kervan_request_seconds_bucket{{{labels},le=\"+Inf\"}} {count}");
        let _ = writeln!(out, "kervan_request_seconds_sum{{{labels}}} {sum}");
        let _ = writeln!(out, "kervan_request_seconds_count{{{labels}}} {count}");
    }
    let gauges: [(&str, &str, &str, u64); 8] = [
        ("kervan_db_pool_connections", "gauge", "Open database connections.", s.pool_size),
        ("kervan_db_pool_idle", "gauge", "Idle database connections.", s.pool_idle),
        ("kervan_cache_hits_total", "counter", "Cached responses served.", s.cache_hits),
        ("kervan_cache_misses_total", "counter", "Cache lookups that found nothing.", s.cache_misses),
        ("kervan_cache_errors_total", "counter", "Cache lookups the store did not answer.", s.cache_errors),
        ("kervan_search_queue_depth", "gauge", "Search syncs queued or being sent.", s.search_queue),
        ("kervan_events_running", "gauge", "Events running now.", s.events_running),
        ("kervan_events_failed_total", "counter", "Events that returned an error or panicked.", s.events_failed),
    ];
    for (name, kind, help, value) in gauges {
        head(&mut out, name, kind, help);
        let _ = writeln!(out, "{name} {value}");
    }
    out
}

fn escape(label: &str) -> String {
    label
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// `api.metrics(path)`: who may read it.
pub struct MetricsRoute<S> {
    pub(crate) path: &'static str,
    pub(crate) middleware: Slot<RequestCtx<S>>,
    pub(crate) public: Option<&'static str>,
}

impl<S: Send + Sync + 'static> MetricsRoute<S> {
    pub(crate) fn new(path: &'static str) -> Self {
        Self { path, middleware: Slot::new("middleware"), public: None }
    }

    /// Guards the endpoint, e.g. with a bearer token your scraper sends. Appends.
    pub fn middleware(&mut self, middleware: impl Hook<RequestCtx<S>>) -> &mut Self {
        self.middleware.push_hook(middleware);
        self
    }

    /// Serves the endpoint to anyone, for a reason you write (e.g. "only reachable on the
    /// internal network"). The metrics show your routes and traffic.
    pub fn public(&mut self, why: &'static str) -> &mut Self {
        self.public = Some(why);
        self
    }
}

pub(crate) struct MetricsHandler {
    pub db: Database,
    pub search: Option<crate::search::SearchRuntime>,
}

impl<S: Send + Sync + 'static> RouteHandler<S> for MetricsHandler {
    fn call(&self, _ctx: RequestCtx<S>) -> BoxFuture<Result<Response, Halt>> {
        let text = render(&snapshot(&self.db, self.search.as_ref()));
        Box::pin(async move {
            Ok(Response::text(axum::http::StatusCode::OK, text)
                .header("content-type", "text/plain; version=0.0.4; charset=utf-8")
                .header("cache-control", "no-store"))
        })
    }

    fn name(&self) -> &'static str {
        "kervan::metrics"
    }
}
