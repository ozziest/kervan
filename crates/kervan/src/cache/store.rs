use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::http::Response;

/// Entries kept before expired ones are swept; past it, the entry closest to expiry is dropped,
/// so many distinct URLs cannot grow memory without bound.
const MAX_ENTRIES: usize = 10_000;

/// A cache store in this process's memory. Each server process has its own; a restart empties
/// it. Pass it to `Api::cache_store`.
#[derive(Debug)]
struct Entry {
    expires: Instant,
    response: Response,
    /// The tables the answer was read from; empty for a time-based entry.
    tags: Vec<&'static str>,
}

/// Responses kept in this process. Its key secret is drawn at random when it is created: the
/// entries die with the process, so no two processes need the same one.
pub struct MemoryStore {
    entries: Mutex<HashMap<String, Entry>>,
    pub(crate) secret: [u8; 32],
}

impl std::fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MemoryStore")
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        let mut secret = [0u8; 32];
        // The operating system's random source; without it no key could be kept secret.
        getrandom::fill(&mut secret).expect("the operating system has no random source for the cache key secret");
        Self { entries: Mutex::default(), secret }
    }
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn get(&self, key: &str, now: Instant) -> Option<Response> {
        let mut entries = self.lock();
        match entries.get(key) {
            Some(entry) if entry.expires > now => Some(entry.response.clone()),
            Some(_) => {
                entries.remove(key);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set(&self, key: String, response: Response, ttl: Duration, tags: Vec<&'static str>, now: Instant) {
        let mut entries = self.lock();
        if entries.len() >= MAX_ENTRIES && !entries.contains_key(&key) {
            entries.retain(|_, entry| entry.expires > now);
            if entries.len() >= MAX_ENTRIES {
                let first = entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires)
                    .map(|(k, _)| k.clone());
                if let Some(first) = first {
                    entries.remove(&first);
                }
            }
        }
        entries.insert(key, Entry { expires: now + ttl, response, tags });
    }

    /// Removes every entry tagged with `table`.
    pub(crate) fn invalidate(&self, table: &str) {
        self.lock().retain(|_, entry| !entry.tags.contains(&table));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        // The lock is never held across an await; a poisoned lock only means a panic elsewhere
        // mid-update, and the entries are still whole values.
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_expire() {
        let store = MemoryStore::new();
        let now = Instant::now();
        store.set("a".into(), Response::no_content(), Duration::from_secs(10), Vec::new(), now);
        assert!(store.get("a", now + Duration::from_secs(9)).is_some());
        assert!(store.get("a", now + Duration::from_secs(10)).is_none());
        assert!(store.get("b", now).is_none());
    }

    #[test]
    fn invalidate_removes_only_tagged_entries() {
        let store = MemoryStore::new();
        let now = Instant::now();
        let ttl = Duration::from_secs(10);
        store.set("users".into(), Response::no_content(), ttl, vec!["users"], now);
        store.set("posts".into(), Response::no_content(), ttl, vec!["posts", "users"], now);
        store.set("tags".into(), Response::no_content(), ttl, vec!["tags"], now);
        store.set("plain".into(), Response::no_content(), ttl, Vec::new(), now);
        store.invalidate("users");
        assert!(store.get("users", now).is_none());
        assert!(store.get("posts", now).is_none());
        assert!(store.get("tags", now).is_some());
        assert!(store.get("plain", now).is_some());
    }
}
