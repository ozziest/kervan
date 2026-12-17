//! Health routes for load balancers and orchestrators: `api.health("/health")` serves
//! `GET <prefix>/health/live` (the process answers) and `GET <prefix>/health/ready` (the
//! process can take traffic: not stopping, and every listed check passes).
//!
//! The answers name the checks and say `ok` or `failed`, nothing more: no error text, version or
//! host reaches the client. A failed check logs its error as a `warn`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use serde_json::{Map, Value, json};

use crate::app::Runtime;

/// How long one readiness check may take before it counts as failed.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

type CheckFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
/// One readiness check, running.
type Run<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
type CheckFn<S> = dyn Fn(Arc<S>) -> CheckFuture + Send + Sync;

/// The readiness checks of `api.health(..)`. The database is always checked.
pub struct Health<S> {
    pub(crate) path: &'static str,
    pub(crate) checks: Vec<Check<S>>,
}

pub(crate) enum Check<S> {
    Search,
    #[cfg(feature = "redis")]
    Redis(crate::redis::RedisStore),
    Custom(&'static str, Arc<CheckFn<S>>),
}

impl<S> Check<S> {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Check::Search => "search",
            #[cfg(feature = "redis")]
            Check::Redis(_) => "redis",
            Check::Custom(name, _) => name,
        }
    }
}

impl<S: Send + Sync + 'static> Health<S> {
    pub(crate) fn new(path: &'static str) -> Self {
        Self { path, checks: Vec::new() }
    }

    /// Ready only while the search engine answers (`api.search_engine(..)` is required).
    pub fn check_search(&mut self) -> &mut Self {
        self.checks.push(Check::Search);
        self
    }

    /// Ready only while Redis answers `PING`.
    #[cfg(feature = "redis")]
    pub fn check_redis(&mut self, store: crate::redis::RedisStore) -> &mut Self {
        self.checks.push(Check::Redis(store));
        self
    }

    /// Your own check, named in the answer: `.check("mailer", mailer_reachable)` with
    /// `async fn mailer_reachable(state: Arc<AppState>) -> Result<(), String>`. The error text
    /// is logged, never sent. Over `CHECK_TIMEOUT` counts as failed.
    pub fn check<F, Fut>(&mut self, name: &'static str, f: F) -> &mut Self
    where
        F: Fn(Arc<S>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.checks
            .push(Check::Custom(name, Arc::new(move |state| Box::pin(f(state)))));
        self
    }
}

/// The two routes, under `prefix`; outside the app's layers, so no middleware stands in the way.
pub(crate) fn routes<S: Send + Sync + 'static>(
    runtime: &Arc<Runtime<S>>,
    health: &Arc<Health<S>>,
    prefix: &str,
) -> axum::Router {
    let base = format!("{prefix}{}", health.path);
    let ready = {
        let (runtime, health) = (Arc::clone(runtime), Arc::clone(health));
        move || {
            let (runtime, health) = (Arc::clone(&runtime), Arc::clone(&health));
            async move { ready(&runtime, &health).await }
        }
    };
    axum::Router::new()
        .route(
            &format!("{base}/live"),
            axum::routing::get(|| async { answer(StatusCode::OK, json!({ "status": "ok" })) }),
        )
        .route(&format!("{base}/ready"), axum::routing::get(ready))
}

/// The two paths, for the route conflict check and the route list.
pub(crate) fn paths(prefix: &str, path: &str) -> [String; 2] {
    [format!("{prefix}{path}/live"), format!("{prefix}{path}/ready")]
}

async fn ready<S: Send + Sync + 'static>(runtime: &Runtime<S>, health: &Health<S>) -> axum::response::Response {
    if runtime.stopping.load(Ordering::SeqCst) {
        return answer(StatusCode::SERVICE_UNAVAILABLE, json!({ "status": "stopping" }));
    }
    let db = async { runtime.db.ping().await.map_err(|e| e.to_string()) };
    let mut names = vec!["db"];
    let mut runs: Vec<Run<'_>> = vec![Box::pin(db)];
    for check in &health.checks {
        names.push(check.name());
        runs.push(match check {
            Check::Search => Box::pin(async {
                match &runtime.search {
                    Some(search) => search.engine.ping().await.map_err(|e| e.to_string()),
                    None => Err("no search engine".into()),
                }
            }),
            #[cfg(feature = "redis")]
            Check::Redis(store) => Box::pin(store.ping()),
            Check::Custom(_, f) => f(Arc::clone(&runtime.state)),
        });
    }
    let results = futures::future::join_all(
        runs.into_iter()
            .map(|run| async move { tokio::time::timeout(CHECK_TIMEOUT, run).await }),
    )
    .await;
    let mut checks = Map::new();
    let mut all_ok = true;
    for (name, result) in names.into_iter().zip(results) {
        let error = match result {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error),
            Err(_) => Some(format!("no answer within {CHECK_TIMEOUT:?}")),
        };
        if let Some(error) = &error {
            all_ok = false;
            tracing::warn!(target: "kervan", check = name, %error, "health: readiness check failed");
        }
        checks.insert(name.into(), json!(if error.is_none() { "ok" } else { "failed" }));
    }
    let (status, word) = if all_ok { (StatusCode::OK, "ok") } else { (StatusCode::SERVICE_UNAVAILABLE, "unavailable") };
    answer(status, json!({ "status": word, "checks": checks }))
}

fn answer(status: StatusCode, body: Value) -> axum::response::Response {
    let mut response = (status, axum::Json(body)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
