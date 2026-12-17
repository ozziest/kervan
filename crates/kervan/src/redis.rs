//! `RedisStore` (feature `redis`): one store that every server process shares, for the response
//! cache and for rate limits.
//!
//! ```ignore
//! let redis = RedisStore::connect("redis://127.0.0.1:6379").await?;
//! api.cache_store(redis.clone());
//! let login = RateLimit::new("login", 5, Duration::from_secs(60)).store(redis.clone());
//! ```
//!
//! Keys:
//! - cache entry: `<Cache prefix>:<scope name>:<keyed hash>` (default prefix `kervan-cache`), with
//!   the ttl. The hash (BLAKE3, `.key_secret(..)`) hides cookies, tokens and addresses.
//! - cache tag: `<namespace>:tag:<table>`, a set of the entry keys that read the table
//! - rate limit: `<namespace>-rate-limit:<limit name>:<keyed hash of the client key>`, with the
//!   window as ttl
//!
//! When Redis cannot be reached, the cache is skipped (the request runs normally) and a rate limit
//! lets the request through, unless the limit has `.fail_closed()`. Both log a `warn`.

use std::time::Duration;

use redis::aio::{ConnectionManager, ConnectionManagerConfig};
use serde_json::{Value, json};

use crate::error::Error;
use crate::http::{Body, Response};

/// A connection to Redis that reconnects by itself. Cloning shares the connection.
#[derive(Clone)]
pub struct RedisStore {
    connection: ConnectionManager,
    namespace: &'static str,
    /// `.key_secret(..)`: required when the store keeps cached responses.
    pub(crate) secret: Option<[u8; 32]>,
}

impl std::fmt::Debug for RedisStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RedisStore({})", self.namespace)
    }
}

/// Deletes every entry key in a tag set, then the set, in one step: an entry stored meanwhile
/// cannot lose its tag.
const INVALIDATE: &str = r"
local keys = redis.call('SMEMBERS', KEYS[1])
for i = 1, #keys, 500 do
  redis.call('DEL', unpack(keys, i, math.min(i + 499, #keys)))
end
redis.call('DEL', KEYS[1])
return #keys
";

impl RedisStore {
    /// Connects to `url` (`redis://host:port/db`, `rediss://` for TLS). Fails at startup if
    /// Redis cannot be reached; later outages are survived (see the module docs).
    pub async fn connect(url: &str) -> Result<Self, Error> {
        let client = redis::Client::open(url).map_err(|e| Error::Config(format!("the Redis URL is invalid: {e}")))?;
        // Short limits: a Redis outage must cost a request about a second (then it runs without
        // the cache), never hang it.
        let config = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(Duration::from_secs(2)))
            .set_response_timeout(Some(Duration::from_secs(1)))
            .set_number_of_retries(2)
            .set_max_delay(Duration::from_millis(500));
        let connection = ConnectionManager::new_with_config(client, config)
            .await
            .map_err(|e| Error::Config(format!("cannot connect to Redis: {e}")))?;
        Ok(Self { connection, namespace: "kervan", secret: None })
    }

    /// The start of tag and rate limit keys (default `kervan`). Two apps that share one Redis
    /// keep apart with it.
    pub fn namespace(mut self, namespace: &'static str) -> Self {
        self.namespace = namespace;
        self
    }

    /// The secret of the keyed hash (BLAKE3) that hides cache keys and rate limit client keys
    /// (addresses, header values). Every server process must use the same one, so they find
    /// each other's entries and counters; read it from the environment:
    /// `.key_secret(&kervan::env::required("KERVAN_REDIS_SECRET")?)?`. At least 32 bytes
    /// (random, e.g. `openssl rand -hex 32`), or `Error::Config`. Required when the store keeps
    /// cached responses (`KERVAN-E040`) or counts a `RateLimit` (`RateLimit::store`). A new secret makes the old entries unreachable; they
    /// expire with their ttl.
    pub fn key_secret(mut self, secret: &str) -> Result<Self, Error> {
        if secret.len() < 32 {
            return Err(Error::Config(format!(
                "the Redis key secret has {} bytes; it needs at least 32 (e.g. `openssl rand -hex 32`)",
                secret.len()
            )));
        }
        self.secret = Some(blake3::derive_key("kervan 2026-12-12 cache key secret", secret.as_bytes()));
        Ok(self)
    }

    /// A handle on the shared connection (auth sessions).
    pub(crate) fn connection(&self) -> ConnectionManager {
        self.connection.clone()
    }

    pub(crate) fn namespace_name(&self) -> &'static str {
        self.namespace
    }

    fn tag_key(&self, table: &str) -> String {
        format!("{}:tag:{table}", self.namespace)
    }

    /// `PING` (readiness checks).
    pub(crate) async fn ping(&self) -> Result<(), String> {
        let mut connection = self.connection.clone();
        redis::cmd("PING")
            .query_async::<String>(&mut connection)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn cache_get(&self, key: &str) -> Result<Option<Response>, ()> {
        let mut connection = self.connection.clone();
        let stored: Option<String> = match redis::cmd("GET")
            .arg(key)
            .query_async(&mut connection)
            .await
        {
            Ok(stored) => stored,
            Err(e) => {
                tracing::warn!(target: "kervan", error = %e, "cache: Redis GET failed; running without the cache");
                return Err(());
            }
        };
        Ok(stored.and_then(|text| decode(&text)))
    }

    pub(crate) async fn cache_set(&self, key: &str, response: &Response, ttl: Duration, tags: &[&'static str]) {
        let millis = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
        let mut pipe = redis::pipe();
        pipe.atomic()
            .cmd("SET")
            .arg(key)
            .arg(encode(response).to_string())
            .arg("PX")
            .arg(millis)
            .ignore();
        for table in tags {
            let tag = self.tag_key(table);
            pipe.cmd("SADD").arg(&tag).arg(key).ignore();
            // The set lives as long as its longest entry.
            pipe.cmd("PEXPIRE").arg(&tag).arg(millis).arg("NX").ignore();
            pipe.cmd("PEXPIRE").arg(&tag).arg(millis).arg("GT").ignore();
        }
        let mut connection = self.connection.clone();
        if let Err(e) = pipe.query_async::<()>(&mut connection).await {
            tracing::warn!(target: "kervan", error = %e, "cache: Redis SET failed; the response was not cached");
        }
    }

    pub(crate) async fn cache_invalidate(&self, table: &str) {
        let mut connection = self.connection.clone();
        let result: Result<i64, _> = redis::cmd("EVAL")
            .arg(INVALIDATE)
            .arg(1)
            .arg(self.tag_key(table))
            .query_async(&mut connection)
            .await;
        if let Err(e) = result {
            tracing::warn!(target: "kervan", table, error = %e,
                "cache: Redis invalidation failed; cached answers stay until their ttl");
        }
    }

    /// Counts one request in a fixed window: `(count, time until the window resets)`.
    /// The key is `<namespace>-rate-limit:<limit name>:<keyed hash>`: the client key (an
    /// address, a header value) is hashed with `.key_secret(..)`, so Redis never holds it in
    /// clear. `RateLimit::store` refuses a store without a secret.
    pub(crate) async fn rate_hit(&self, name: &str, client: &str, window: Duration) -> Result<(u64, Duration), String> {
        let secret = self
            .secret
            .as_ref()
            .ok_or("the Redis store has no key secret")?;
        let key = format!("{}-rate-limit:{name}:{}", self.namespace, rate_hash(secret, name, client));
        let millis = u64::try_from(window.as_millis()).unwrap_or(u64::MAX);
        let mut connection = self.connection.clone();
        let (count, left): (u64, i64) = redis::pipe()
            .atomic()
            .cmd("INCR")
            .arg(&key)
            .cmd("PEXPIRE")
            .arg(&key)
            .arg(millis)
            .arg("NX")
            .ignore()
            .cmd("PTTL")
            .arg(&key)
            .query_async(&mut connection)
            .await
            .map_err(|e| e.to_string())?;
        let left = u64::try_from(left).map_or(window, Duration::from_millis);
        Ok((count, left))
    }
}

/// The limit name and the client key, each with its length first (so no two pairs run into
/// each other), after a label that keeps these hashes apart from cache keys.
fn rate_hash(secret: &[u8; 32], name: &str, client: &str) -> String {
    let mut hasher = blake3::Hasher::new_keyed(secret);
    hasher.update(b"kervan rate limit\0");
    for part in [name, client] {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

fn encode(response: &Response) -> Value {
    let body = match &response.body {
        Body::Json(v) => json!({ "json": v }),
        Body::Text(t) => json!({ "text": t }),
        Body::Html(h) => json!({ "html": h }),
        Body::Empty => Value::Null,
    };
    json!({ "status": response.status.as_u16(), "headers": response.headers, "body": body })
}

fn decode(text: &str) -> Option<Response> {
    let v: Value = serde_json::from_str(text).ok()?;
    let status = axum::http::StatusCode::from_u16(u16::try_from(v["status"].as_u64()?).ok()?).ok()?;
    let headers = v["headers"]
        .as_array()?
        .iter()
        .map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string())))
        .collect::<Option<Vec<_>>>()?;
    let body = match &v["body"] {
        Value::Null => Body::Empty,
        b if b.get("json").is_some() => Body::Json(b["json"].clone()),
        b if b.get("text").is_some() => Body::Text(b["text"].as_str()?.to_string()),
        b => Body::Html(b["html"].as_str()?.to_string()),
    };
    Some(Response { status, headers, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responses_round_trip() {
        for response in [
            Response::ok(json!({ "a": [1, null] })).header("x-a", "b"),
            Response::text(axum::http::StatusCode::OK, "hi"),
            Response::no_content(),
        ] {
            assert_eq!(decode(&encode(&response).to_string()), Some(response));
        }
        assert_eq!(decode("nonsense"), None);
    }
}
