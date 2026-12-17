//! Cached responses in this process. A scope names the parts of the request that go into the
//! key (besides the method, path and query string); tags let writes to a table clear entries.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::request::Req;

pub struct CacheScope {
    pub name: &'static str,
    pub parts: fn(&Req) -> Vec<String>,
}

struct Entry {
    body: Value,
    expires: Instant,
    tables: Vec<&'static str>,
}

pub struct MemoryCache {
    entries: Mutex<HashMap<blake3::Hash, Entry>>,
    // Keys are hashed with a secret, so a stored key never holds a token in clear.
    secret: [u8; 32],
}

impl Default for MemoryCache {
    fn default() -> Self {
        Self { entries: Mutex::default(), secret: rand::random() }
    }
}

impl MemoryCache {
    pub fn key(&self, method: &str, req: &Req, scope: &CacheScope) -> blake3::Hash {
        let mut hasher = blake3::Hasher::new_keyed(&self.secret);
        for part in [method.to_string(), req.uri.clone(), scope.name.to_string()]
            .into_iter()
            .chain((scope.parts)(req))
        {
            hasher
                .update(&(part.len() as u64).to_le_bytes())
                .update(part.as_bytes());
        }
        hasher.finalize()
    }

    pub fn get(&self, key: &blake3::Hash) -> Option<Value> {
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        match entries.get(key) {
            Some(entry) if entry.expires > Instant::now() => Some(entry.body.clone()),
            Some(_) => {
                entries.remove(key);
                None
            }
            None => None,
        }
    }

    pub fn set(&self, key: blake3::Hash, body: Value, ttl: Duration, tables: Vec<&'static str>) {
        let entry = Entry { body, expires: Instant::now() + ttl, tables };
        self.entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, entry);
    }

    pub fn invalidate(&self, table: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|_, entry| !entry.tables.contains(&table));
    }
}
