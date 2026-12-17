use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;

use super::KeyBy;
use super::store::Store;
use crate::error::{ApiError, Halt};
use crate::http::Request;

/// `max` requests per `window` and key. Cloning shares the counters.
#[derive(Clone, Debug)]
pub struct RateLimit {
    name: &'static str,
    max: u64,
    window: Duration,
    key: KeyBy,
    header_prefix: &'static str,
    store: Counters,
    fail_closed: bool,
}

/// Where a limit counts.
#[derive(Clone, Debug)]
enum Counters {
    Memory(Arc<Store>),
    #[cfg(feature = "redis")]
    Redis(crate::redis::RedisStore),
}

impl RateLimit {
    /// `RateLimit::new("login", 5, Duration::from_secs(60))`: 5 per minute per client IP.
    pub fn new(name: &'static str, max: u64, window: Duration) -> Self {
        Self {
            name,
            max,
            window,
            key: KeyBy::Ip,
            header_prefix: "RateLimit",
            store: Counters::Memory(Arc::new(Store::default())),
            fail_closed: false,
        }
    }

    /// Whose requests count together (default `KeyBy::Ip`).
    pub fn key(mut self, key: KeyBy) -> Self {
        self.key = key;
        self
    }

    /// `X-<prefix>-Limit` / `X-<prefix>-Remaining` (default `RateLimit`).
    pub fn header_prefix(mut self, prefix: &'static str) -> Self {
        self.header_prefix = prefix;
        self
    }

    /// Counts in Redis, so every server process shares the counters (feature `redis`). The
    /// store needs `.key_secret(..)`: client keys are stored hashed. Without one this is
    /// `Error::Config`, at startup, never a silently weaker limit.
    #[cfg(feature = "redis")]
    pub fn store(mut self, store: crate::redis::RedisStore) -> Result<Self, crate::error::Error> {
        if store.secret.is_none() {
            return Err(crate::error::Error::Config(format!(
                "rate limit `{}`: the Redis store has no key secret; add \
                 `.key_secret(&kervan::env::required(\"KERVAN_REDIS_SECRET\")?)?`",
                self.name
            )));
        }
        self.store = Counters::Redis(store);
        Ok(self)
    }

    /// When the store cannot be reached, refuse the request with `503` instead of letting it
    /// through. For limits that protect against abuse (login, password reset). Only a Redis store
    /// can be unreachable.
    pub fn fail_closed(mut self) -> Self {
        self.fail_closed = true;
        self
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Counts this request. Over the limit: `429`, code `rate_limit.exceeded`, with
    /// `Retry-After` and the limit headers, as a `Halt` to return with `?`.
    pub async fn check(&self, req: &Request) -> Result<(), Halt> {
        let client = self.key.of(req);
        let (count, resets_in) = match &self.store {
            Counters::Memory(store) => {
                let hit = store.hit(client, self.window, Instant::now());
                (hit.count, hit.resets_in)
            }
            #[cfg(feature = "redis")]
            Counters::Redis(store) => match store.rate_hit(self.name, &client, self.window).await {
                Ok(hit) => hit,
                Err(e) if self.fail_closed => {
                    tracing::warn!(target: "kervan", limit = self.name, error = %e, "rate limit store unreachable; refusing");
                    return Err(ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "rate_limit.unavailable",
                        "Service unavailable.",
                    )
                    .into());
                }
                Err(e) => {
                    tracing::warn!(target: "kervan", limit = self.name, error = %e, "rate limit store unreachable; letting the request through");
                    return Ok(());
                }
            },
        };
        if count <= self.max {
            return Ok(());
        }
        tracing::debug!(target: "kervan", limit = self.name, "rate limit exceeded");
        let retry_after = resets_in.as_secs().max(1);
        let error = ApiError::new(StatusCode::TOO_MANY_REQUESTS, "rate_limit.exceeded", "Rate limit exceeded.")
            .param("retry_after", retry_after)
            .header(format!("x-{}-limit", self.header_prefix.to_ascii_lowercase()), self.max.to_string())
            .header(format!("x-{}-remaining", self.header_prefix.to_ascii_lowercase()), "0")
            .header("retry-after", retry_after.to_string());
        Err(error.into())
    }
}
