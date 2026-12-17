//! The per-request collector: a task-local the inspector layer opens around each request.
//! Kervan's own code reports into it (`note_*`, `watch`); with no inspector, each call is one
//! failed `try_with` and nothing else.
//!
//! Task-local, like `trace.rs`, so parallel requests never mix. Work moved to another task
//! (`tokio::spawn`, detached events) is not seen.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::entry::{LogLine, Query};

/// Most queries one entry keeps; the rest are only counted.
pub(crate) const MAX_QUERIES: usize = 200;
/// Most log lines one entry keeps; the rest are only counted.
pub(crate) const MAX_LOGS: usize = 200;
/// Largest request or response body kept, in bytes.
pub(crate) const MAX_BODY: usize = 64 * 1024;

/// What the request reported while it ran.
#[derive(Default)]
pub(crate) struct Pending {
    pub route: Option<String>,
    /// The body as read (at most `MAX_BODY` bytes), its content type, and its full size.
    pub body: Option<(Vec<u8>, String, usize)>,
    pub steps: Vec<String>,
    pub queries: Vec<Query>,
    pub queries_dropped: usize,
    pub logs: Vec<LogLine>,
    pub logs_dropped: usize,
    /// The detail of an internal error (never sent to the client).
    pub detail: Option<String>,
}

pub(crate) type Shared = Arc<Mutex<Pending>>;

tokio::task_local! {
    static CURRENT: Shared;
}

/// Runs `f` with a fresh collector and returns what it collected.
pub(crate) async fn collect<F: Future>(f: F) -> (F::Output, Pending) {
    let pending: Shared = Arc::default();
    let out = CURRENT.scope(Arc::clone(&pending), f).await;
    let collected = std::mem::take(&mut *lock(&pending));
    (out, collected)
}

fn lock(pending: &Shared) -> std::sync::MutexGuard<'_, Pending> {
    // A poisoned lock only means a report panicked mid-push; the data stays usable.
    pending
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with(f: impl FnOnce(&mut Pending)) {
    let _ = CURRENT.try_with(|pending| f(&mut lock(pending)));
}

pub(crate) fn active() -> bool {
    CURRENT.try_with(|_| ()).is_ok()
}

/// The route pattern that matched (`/api/users/{id}`).
pub(crate) fn note_route(path: &str) {
    with(|p| p.route = Some(path.to_string()));
}

/// The request body as Kervan read it.
pub(crate) fn note_body(bytes: &[u8], content_type: &str) {
    with(|p| {
        let kept = bytes[..bytes.len().min(MAX_BODY)].to_vec();
        p.body = Some((kept, content_type.to_string(), bytes.len()));
    });
}

/// The steps `trace::record` saw (`x-kervan-steps`).
pub(crate) fn note_steps(steps: &[String]) {
    with(|p| p.steps = steps.to_vec());
}

/// An internal error's detail.
pub(crate) fn note_detail(detail: &str) {
    with(|p| p.detail = Some(detail.to_string()));
}

pub(crate) fn note_log(line: LogLine) {
    with(|p| {
        if p.logs.len() < MAX_LOGS {
            p.logs.push(line);
        } else {
            p.logs_dropped += 1;
        }
    });
}

fn note_query(sql: &str, took: Duration, ok: bool) {
    with(|p| {
        if p.queries.len() < MAX_QUERIES {
            p.queries.push(Query { sql: sql.to_string(), took, ok });
        } else {
            p.queries_dropped += 1;
        }
    });
}

/// Runs one SQL statement and records its text (placeholders only, never values) and duration.
pub(crate) async fn watch<T, E>(sql: &str, run: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    // A span per statement (OpenTelemetry: a client span). The text has placeholders only;
    // parameter values never reach a span.
    let span = tracing::debug_span!(target: "kervan::sql", "sql", otel.kind = "client", db.query.text = %sql);
    let run = tracing::Instrument::instrument(run, span);
    if !active() {
        return run.await;
    }
    let started = Instant::now();
    let out = run.await;
    note_query(sql, started.elapsed(), out.is_ok());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reports_land_in_their_own_request_only() {
        let (_, a) = collect(async {
            note_route("/a");
            let _: Result<(), ()> = watch("SELECT 1", async { Ok(()) }).await;
        })
        .await;
        let (_, b) = collect(async { note_route("/b") }).await;
        assert_eq!(a.route.as_deref(), Some("/a"));
        assert_eq!(a.queries.len(), 1);
        assert_eq!(b.route.as_deref(), Some("/b"));
        assert!(b.queries.is_empty());
    }

    #[tokio::test]
    async fn nothing_happens_outside_a_request() {
        assert!(!active());
        note_route("/x");
        let out: Result<u8, ()> = watch("SELECT 1", async { Ok(7) }).await;
        assert_eq!(out, Ok(7));
    }

    #[tokio::test]
    async fn queries_over_the_limit_are_counted() {
        let (_, p) = collect(async {
            for _ in 0..MAX_QUERIES + 3 {
                let _: Result<(), ()> = watch("SELECT 1", async { Ok(()) }).await;
            }
        })
        .await;
        assert_eq!(p.queries.len(), MAX_QUERIES);
        assert_eq!(p.queries_dropped, 3);
    }
}
