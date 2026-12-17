//! Graceful shutdown: stop taking connections, let running work finish within
//! `AppConfig::shutdown_timeout`, log what was left, close the pool.

use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::built::Runtime;
use crate::error::Error;

/// SIGTERM (what Docker, Kubernetes and systemd send) or Ctrl-C.
pub(crate) async fn signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(target: "kervan", %error, "cannot listen for Ctrl-C");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut term) => {
                term.recv().await;
            }
            Err(error) => {
                tracing::error!(target: "kervan", %error, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = term => {}
    }
}

pub(crate) async fn serve<S: Send + Sync + 'static>(
    listener: TcpListener,
    service: axum::extract::connect_info::IntoMakeServiceWithConnectInfo<axum::Router, std::net::SocketAddr>,
    shutdown: impl Future<Output = ()> + Send + 'static,
    runtime: &Arc<Runtime<S>>,
) -> Result<(), Error> {
    let signalled = Arc::new(OnceLock::new());
    let started = Arc::new(Notify::new());
    let stopping = {
        let (signalled, started) = (Arc::clone(&signalled), Arc::clone(&started));
        let runtime = Arc::clone(runtime);
        async move {
            shutdown.await;
            let _ = signalled.set(Instant::now());
            runtime.stopping.store(true, Ordering::SeqCst);
            tracing::info!(target: "kervan", "shutting down: no new connections, waiting for running requests");
            // `notify_one` keeps a permit, so the waiter below sees it even if it starts later.
            started.notify_one();
        }
    };
    let server = axum::serve(listener, service).with_graceful_shutdown(stopping);
    let timeout = runtime.config.shutdown_timeout;
    // Counts only from the signal; until then the server runs.
    let cut_off = async {
        started.notified().await;
        tokio::time::sleep(timeout).await;
    };
    tokio::select! {
        served = server => served?,
        () = cut_off => tracing::warn!(target: "kervan", ?timeout,
            "shutdown: requests were still running after the shutdown timeout; they are cut off"),
    }
    let deadline = signalled.get().copied().unwrap_or_else(Instant::now) + timeout;
    drain(runtime, deadline).await;
    runtime.db.close().await;
    tracing::info!(target: "kervan", "stopped");
    Ok(())
}

/// Waits for events and search syncs until `deadline`, then logs what is left.
async fn drain<S>(runtime: &Runtime<S>, deadline: Instant) {
    let work = async {
        crate::hooks::event::settled().await;
        if let Some(search) = &runtime.search {
            search.settled().await;
        }
    };
    if tokio::time::timeout_at(deadline, work).await.is_err() {
        let events = crate::hooks::event::running();
        let search = runtime.search.as_ref().map_or(0, |s| s.pending());
        tracing::warn!(target: "kervan", events, search_syncs = search, timeout = ?runtime.config.shutdown_timeout,
            "shutdown: work still running after the shutdown timeout is lost (rerun `kervan search reindex` for search)");
    }
}
