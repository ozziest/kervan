use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::Notify;

use futures::FutureExt;

use super::BoxFuture;
use crate::error::TaskResult;

/// Something that can run as an event. Every `async fn(ctx: C) -> TaskResult` is one.
pub trait Event<C>: Send + Sync + 'static {
    fn call(&self, ctx: C) -> BoxFuture<TaskResult>;
    fn name(&self) -> &'static str;
}

impl<C, F, Fut> Event<C> for F
where
    C: Send + 'static,
    F: Fn(C) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = TaskResult> + Send + 'static,
{
    fn call(&self, ctx: C) -> BoxFuture<TaskResult> {
        Box::pin(self(ctx))
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<F>()
    }
}

/// Events running in this process, for graceful shutdown and metrics.
static RUNNING: AtomicUsize = AtomicUsize::new(0);
static IDLE: Notify = Notify::const_new();

/// Counts one running event until dropped, also when the task is cancelled.
struct Running;

impl Running {
    fn start() -> Self {
        RUNNING.fetch_add(1, Ordering::SeqCst);
        Running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if RUNNING.fetch_sub(1, Ordering::SeqCst) == 1 {
            IDLE.notify_waiters();
        }
    }
}

/// How many events are running in this process.
pub(crate) fn running() -> usize {
    RUNNING.load(Ordering::SeqCst)
}

/// Waits until no event runs.
pub(crate) async fn settled() {
    loop {
        let idle = IDLE.notified();
        if running() == 0 {
            return;
        }
        idle.await;
    }
}

/// Starts an event on its own task. Errors and panics are logged; nothing reaches the response.
pub(crate) fn spawn<C: Send + 'static>(event: Arc<dyn Event<C>>, ctx: C) {
    let name = event.name();
    // `AssertUnwindSafe`: if the event panics, its context copy is dropped and never reused.
    let fut = AssertUnwindSafe(event.call(ctx)).catch_unwind();
    let running = Running::start();
    tokio::spawn(async move {
        let _running = running;
        match fut.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                crate::metrics::event_failed();
                tracing::error!(target: "kervan", event = name, %error, "event failed")
            }
            Err(_) => {
                crate::metrics::event_failed();
                tracing::error!(target: "kervan", event = name, "event panicked")
            }
        }
    });
}
