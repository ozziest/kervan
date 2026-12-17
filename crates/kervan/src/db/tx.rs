use std::sync::Arc;

use sqlx::{Postgres, Sqlite, Transaction};
use tokio::sync::Mutex;

pub(crate) enum Tx {
    Sqlite(Transaction<'static, Sqlite>),
    Postgres(Transaction<'static, Postgres>),
    #[cfg(feature = "mysql")]
    MySql(Transaction<'static, sqlx::MySql>),
}

/// The shared box that holds a request transaction ("model A").
///
/// The request `Db` and the wrapper each hold a clone. At the end the wrapper empties the box
/// and commits or rolls back, no matter what happened to the context. A `Db` that escaped the
/// request then finds the box empty and gets a clear error instead of writing silently.
#[derive(Clone)]
pub struct TxHandle(pub(crate) Arc<Mutex<Option<Tx>>>);

impl TxHandle {
    pub(crate) fn new(tx: Tx) -> Self {
        TxHandle(Arc::new(Mutex::new(Some(tx))))
    }

    /// Commits (`true`) or rolls back (`false`). A second call does nothing and returns `Ok(false)`.
    pub async fn finish(&self, commit: bool) -> Result<bool, sqlx::Error> {
        let tx = self.0.lock().await.take();
        match (tx, commit) {
            (None, _) => Ok(false),
            (Some(Tx::Sqlite(tx)), true) => tx.commit().await.map(|_| true),
            (Some(Tx::Sqlite(tx)), false) => tx.rollback().await.map(|_| true),
            (Some(Tx::Postgres(tx)), true) => tx.commit().await.map(|_| true),
            (Some(Tx::Postgres(tx)), false) => tx.rollback().await.map(|_| true),
            #[cfg(feature = "mysql")]
            (Some(Tx::MySql(tx)), true) => tx.commit().await.map(|_| true),
            #[cfg(feature = "mysql")]
            (Some(Tx::MySql(tx)), false) => tx.rollback().await.map(|_| true),
        }
    }
}
