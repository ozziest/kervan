use std::time::{Duration, Instant};

use super::MemoryStore;
use crate::http::Response;

/// Where cached responses are kept: `api.cache_store(MemoryStore::new())`, or with the `redis`
/// feature `api.cache_store(redis_store.clone())`.
///
/// A store that cannot be reached is never an error for the client: the request runs without
/// the cache and a `warn` is logged. A write that cannot clear the cache is logged the same way;
/// the ttl is then the limit on stale answers.
#[derive(Debug, Clone)]
pub enum CacheStore {
    Memory(std::sync::Arc<MemoryStore>),
    #[cfg(feature = "redis")]
    Redis(crate::redis::RedisStore),
}

impl From<MemoryStore> for CacheStore {
    fn from(store: MemoryStore) -> Self {
        CacheStore::Memory(std::sync::Arc::new(store))
    }
}

#[cfg(feature = "redis")]
impl From<crate::redis::RedisStore> for CacheStore {
    fn from(store: crate::redis::RedisStore) -> Self {
        CacheStore::Redis(store)
    }
}

impl CacheStore {
    /// The secret of the keyed hash that turns a request key into a stored key; `None` for a
    /// `RedisStore` without `.key_secret(..)` (`Api::build()` refuses that, `KERVAN-E040`).
    pub(crate) fn secret(&self) -> Option<&[u8; 32]> {
        match self {
            CacheStore::Memory(store) => Some(&store.secret),
            #[cfg(feature = "redis")]
            CacheStore::Redis(store) => store.secret.as_ref(),
        }
    }

    /// `Err(())` when the store cannot be reached (already logged): the caller then skips the
    /// cache for this request, storing included, so an outage costs one timeout, not two.
    pub(crate) async fn get(&self, key: &str) -> Result<Option<Response>, ()> {
        let found = match self {
            CacheStore::Memory(store) => Ok(store.get(key, Instant::now())),
            #[cfg(feature = "redis")]
            CacheStore::Redis(store) => store.cache_get(key).await,
        };
        match &found {
            Ok(Some(_)) => crate::metrics::cache_hit(),
            Ok(None) => crate::metrics::cache_miss(),
            Err(()) => crate::metrics::cache_error(),
        }
        found
    }

    pub(crate) async fn set(&self, key: String, response: Response, ttl: Duration, tags: Vec<&'static str>) {
        match self {
            CacheStore::Memory(store) => store.set(key, response, ttl, tags, Instant::now()),
            #[cfg(feature = "redis")]
            CacheStore::Redis(store) => store.cache_set(&key, &response, ttl, &tags).await,
        }
    }

    pub(crate) async fn invalidate(&self, table: &str) {
        match self {
            CacheStore::Memory(store) => store.invalidate(table),
            #[cfg(feature = "redis")]
            CacheStore::Redis(store) => store.cache_invalidate(table).await,
        }
    }
}
