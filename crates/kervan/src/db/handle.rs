use std::sync::{Arc, Mutex};

use sea_query::{PostgresQueryBuilder, QueryStatementWriter, SqliteQueryBuilder, Values};

use super::tx::{Tx, TxHandle};
use super::{Backend, Database};
use crate::cache::CacheStore;
use crate::schema::Table;
use crate::search::{SearchIndex, SearchOp, SearchRuntime};

/// The database handle in every context (`ctx.db`). Cheap to clone.
///
/// Inside an endpoint with `.transaction()` it points at the request transaction; otherwise at
/// the pool. Events always get a pool handle (see [`Db::detached`]).
#[derive(Clone)]
pub struct Db {
    pub(crate) pool: Database,
    pub(crate) tx: Option<TxHandle>,
    /// `Api::cache_store(..)`, for `invalidate_cache`.
    pub(crate) cache: Option<CacheStore>,
    /// `Api::search_engine(..)`, for `sync_search`.
    pub(crate) search: Option<SearchRuntime>,
    /// Inside a transaction: work to do after the commit (the wrapper keeps a clone).
    pub(crate) pending: Option<Pending>,
}

/// Work asked for inside a transaction, done only after its commit.
#[derive(Default)]
pub(crate) struct AfterCommit {
    /// Tables `invalidate_cache` was called for.
    pub tables: Vec<&'static str>,
    /// Rows `sync_search` was called for.
    pub search: Vec<SearchOp>,
}

pub(crate) type Pending = Arc<Mutex<AfterCommit>>;

impl Db {
    pub fn new(pool: Database) -> Self {
        Self { pool, tx: None, cache: None, search: None, pending: None }
    }

    pub(crate) fn with_cache(mut self, cache: Option<CacheStore>) -> Self {
        self.cache = cache;
        self
    }

    pub(crate) fn with_search(mut self, search: Option<SearchRuntime>) -> Self {
        self.search = search;
        self
    }

    /// Sends the current state of row `id` to `index` (its document, or a removal when the row
    /// is gone or soft-deleted). For hooks and custom routes that write to an indexed table
    /// themselves (`raw_execute`, another table than the endpoint's).
    ///
    /// Inside a transaction it waits for the commit and is dropped on a rollback; otherwise it is
    /// queued now. Never waits for the engine. Without `Api::search_engine` it does nothing.
    pub fn sync_search(&self, index: &SearchIndex, id: impl Into<serde_json::Value>) {
        let Some(search) = &self.search else { return };
        let op = SearchOp { index: *index, id: id.into() };
        match &self.pending {
            Some(pending) => pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .search
                .push(op),
            None => search.send([op]),
        }
    }

    /// Removes every tagged cache entry that read `table`. For hooks and custom routes that write
    /// to a cached table themselves (`raw_execute`, other tables than the endpoint's).
    ///
    /// Inside a transaction it waits for the commit and is dropped on a rollback; otherwise it
    /// runs now. Without `Api::cache_store` nothing is cached, so it does nothing.
    pub async fn invalidate_cache(&self, table: &Table) {
        let Some(store) = &self.cache else { return };
        match &self.pending {
            Some(pending) => pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .tables
                .push(table.name),
            None => store.invalidate(table.name).await,
        }
    }

    /// A handle whose pool connects only if a query runs. For unit tests of hooks.
    pub fn lazy_for_tests() -> Self {
        Self::new(Database::lazy_for_tests())
    }

    /// Opens a transaction. Returns the request handle and the handle the wrapper keeps.
    pub(crate) async fn begin(pool: &Database) -> Result<(Db, TxHandle), sqlx::Error> {
        let tx = match pool {
            Database::Sqlite(p) => Tx::Sqlite(p.begin().await?),
            Database::Postgres(p) => Tx::Postgres(p.begin().await?),
            #[cfg(feature = "mysql")]
            Database::MySql(p) => Tx::MySql(p.begin().await?),
        };
        let handle = TxHandle::new(tx);
        Ok((Db { pool: pool.clone(), tx: Some(handle.clone()), cache: None, search: None, pending: None }, handle))
    }

    /// Same pool, never the transaction. Events receive this.
    pub fn detached(&self) -> Db {
        Db { pool: self.pool.clone(), tx: None, cache: self.cache.clone(), search: self.search.clone(), pending: None }
    }

    pub fn is_transaction(&self) -> bool {
        self.tx.is_some()
    }

    pub fn backend(&self) -> Backend {
        self.pool.backend()
    }

    pub fn pool(&self) -> &Database {
        &self.pool
    }

    /// Renders a sea-query statement for this backend (`?` for SQLite, `$1` for Postgres).
    pub(crate) fn render<S: QueryStatementWriter>(&self, stmt: &S) -> (String, Values) {
        match self.backend() {
            Backend::Sqlite => stmt.build(SqliteQueryBuilder),
            Backend::Postgres => stmt.build(PostgresQueryBuilder),
            #[cfg(feature = "mysql")]
            Backend::MySql => stmt.build(sea_query::MysqlQueryBuilder),
        }
    }
}
