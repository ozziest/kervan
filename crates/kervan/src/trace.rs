//! The per-request step log.
//!
//! Each handler step is (1) recorded into a task-local log when one is active and (2) written to
//! `tracing` at debug level with the same label `--explain` prints. The log backs the
//! `x-kervan-steps` dev header and Kervan's own test that `describe()` matches what really runs.
//!
//! Why not `tracing` for verification: its callsite interest cache is process-wide, so events
//! are lost in parallel tests. The task-local log is deterministic per request.

use std::future::Future;
use std::sync::{Arc, Mutex};

tokio::task_local! {
    static RECORDER: Arc<Mutex<Vec<String>>>;
}

/// Records one step.
pub fn step(label: impl Into<String>) {
    let label = label.into();
    tracing::debug!(target: "kervan::step", step = label.as_str());
    let _ = RECORDER.try_with(|log| {
        // A poisoned lock only means another step panicked mid-push; the log stays usable.
        let mut log = log.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        log.push(label);
    });
}

/// `> before_insert my_api::hooks::hash_password`
pub fn hook_label(slot: &str, name: &str) -> String {
    format!("> {slot} {name}")
}

/// `> after_insert event my_api::hooks::log_attempt`
pub fn event_label(slot: &str, name: &str) -> String {
    format!("> {slot} event {name}")
}

/// Runs `f` and returns the steps recorded inside it (same task only).
pub async fn record<F: Future>(f: F) -> (F::Output, Vec<String>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let out = RECORDER.scope(Arc::clone(&log), f).await;
    let steps = log
        .lock()
        .map(|l| l.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
    (out, steps)
}
