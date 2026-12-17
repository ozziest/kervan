//! Keeping indexes in step with the database (the Scout model: after the commit, retried, logged).
//!
//! A write puts `(index, primary key)` on one queue after its commit. One worker takes them in
//! order, **reads the row from the database at that moment** and sends what it finds: the row's
//! document, or a removal when the row is gone or soft-deleted. Because the worker always sends
//! the latest committed state and works in order, a retried old change cannot overwrite a newer
//! one.
//!
//! Failures are retried (0.5 s, 2 s, 8 s) and then logged with `tracing::error!`; the client's
//! response never waits for or depends on the engine. A process that stops with changes still in
//! the queue loses them: `kervan search reindex` rebuilds an index from the database.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{Notify, mpsc};

use super::{SearchEngine, SearchError, SearchIndex};
use crate::db::{Database, Db};
use crate::query::SelectQuery;

/// Changes waiting at most; past this a change is dropped and logged (reindex repairs it).
const QUEUE: usize = 10_000;
/// Waits before the 2nd, 3rd and 4th attempt.
const RETRIES: [Duration; 3] = [Duration::from_millis(500), Duration::from_secs(2), Duration::from_secs(8)];

/// One change to send: make the index hold the current state of this row.
#[derive(Debug, Clone)]
pub(crate) struct SearchOp {
    pub index: SearchIndex,
    pub id: Value,
}

/// `Api::search_engine(..)` and its sync queue. Cheap to clone.
#[derive(Clone)]
pub struct SearchRuntime {
    pub(crate) engine: Arc<dyn SearchEngine>,
    queue: Arc<Queue>,
}

struct Queue {
    sender: OnceLock<mpsc::Sender<SearchOp>>,
    /// Queued plus being sent; `settled` waits for zero.
    open: AtomicUsize,
    idle: Notify,
    /// The pool the worker reads rows with (set when the app is built).
    db: Mutex<Option<Database>>,
}

impl std::fmt::Debug for SearchRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchRuntime").finish_non_exhaustive()
    }
}

impl SearchRuntime {
    pub(crate) fn new(engine: Arc<dyn SearchEngine>) -> Self {
        let queue =
            Queue { sender: OnceLock::new(), open: AtomicUsize::new(0), idle: Notify::new(), db: Mutex::new(None) };
        Self { engine, queue: Arc::new(queue) }
    }

    pub(crate) fn engine(&self) -> &dyn SearchEngine {
        self.engine.as_ref()
    }

    pub(crate) fn set_database(&self, db: Database) {
        *self.queue.db.lock().unwrap_or_else(|p| p.into_inner()) = Some(db);
    }

    /// Queues changes; never waits. The worker starts with the first change (inside the server's
    /// tokio runtime).
    pub(crate) fn send(&self, ops: impl IntoIterator<Item = SearchOp>) {
        let sender = self.queue.sender.get_or_init(|| {
            let (sender, receiver) = mpsc::channel(QUEUE);
            tokio::spawn(worker(self.clone(), receiver));
            sender
        });
        for op in ops {
            self.queue.open.fetch_add(1, Ordering::SeqCst);
            if let Err(error) = sender.try_send(op) {
                self.done();
                let op = match error {
                    mpsc::error::TrySendError::Full(op) | mpsc::error::TrySendError::Closed(op) => op,
                };
                tracing::error!(target: "kervan", index = op.index.name, id = %op.id,
                    "search: the sync queue is full; this change is dropped (run `kervan search reindex`)");
            }
        }
    }

    /// Changes queued or being sent.
    pub(crate) fn pending(&self) -> usize {
        self.queue.open.load(Ordering::SeqCst)
    }

    /// Waits until every queued change was sent (or given up). For tests and graceful shutdown.
    pub async fn settled(&self) {
        loop {
            let idle = self.queue.idle.notified();
            if self.queue.open.load(Ordering::SeqCst) == 0 {
                return;
            }
            idle.await;
        }
    }

    fn done(&self) {
        if self.queue.open.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.queue.idle.notify_waiters();
        }
    }

    fn database(&self) -> Option<Database> {
        self.queue
            .db
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

async fn worker(runtime: SearchRuntime, mut receiver: mpsc::Receiver<SearchOp>) {
    while let Some(op) = receiver.recv().await {
        let mut attempt = 0;
        loop {
            match sync_one(&runtime, &op).await {
                Ok(()) => break,
                Err(SearchError::Unavailable(reason)) if attempt < RETRIES.len() => {
                    tracing::warn!(target: "kervan", index = op.index.name, id = %op.id, %reason,
                        "search: sync failed, retrying");
                    tokio::time::sleep(RETRIES[attempt]).await;
                    attempt += 1;
                }
                Err(error) => {
                    tracing::error!(target: "kervan", index = op.index.name, table = op.index.table.name,
                        id = %op.id, %error, "search: sync gave up; the index misses this change (run `kervan search reindex`)");
                    break;
                }
            }
        }
        runtime.done();
    }
}

/// Reads the row now and sends its document, or removes it when it is gone or soft-deleted.
async fn sync_one(runtime: &SearchRuntime, op: &SearchOp) -> Result<(), SearchError> {
    let db = runtime
        .database()
        .ok_or_else(|| SearchError::Rejected("the app has no database yet".into()))?;
    let row = read_row(&Db::new(db), &op.index, &op.id).await?;
    let engine = runtime.engine();
    match row {
        Some(row) if !op.index.is_deleted(&row) => {
            let doc = op.index.document(&row)?;
            engine.upsert(&op.index, std::slice::from_ref(&doc)).await
        }
        _ => engine.remove(&op.index, std::slice::from_ref(&op.id)).await,
    }
}

async fn read_row(db: &Db, index: &SearchIndex, id: &Value) -> Result<Option<crate::record::Record>, SearchError> {
    let mut query = SelectQuery::new(index.table);
    query
        .where_eq(index.table.primary_key, id.clone())
        .map_err(|e| SearchError::Rejected(format!("bad id {id}: {e}")))?;
    // A database error is worth a retry, like an engine error.
    db.first(&query)
        .await
        .map_err(|e| SearchError::Unavailable(format!("cannot read the row: {e}")))
}
