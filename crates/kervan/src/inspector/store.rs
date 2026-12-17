//! The last `capacity` entries, in memory. The oldest goes when a new one comes in; everything
//! goes when the process stops.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::entry::Entry;

pub(crate) struct Store {
    entries: Mutex<VecDeque<Arc<Entry>>>,
    capacity: usize,
    next_id: AtomicU64,
    /// Each new entry, for `/_inspector/stream`. A slow listener misses entries, never blocks.
    live: tokio::sync::broadcast::Sender<Arc<Entry>>,
}

/// Which entries the list returns.
#[derive(Debug, Default)]
pub(crate) struct Filter {
    /// `2` keeps 2xx, `4` keeps 4xx ...
    pub status_class: Option<u16>,
    /// Only entries that ended with status 400 or more.
    pub errors: bool,
    /// Only entries with a warning.
    pub warned: bool,
    /// The path contains this text.
    pub path: Option<String>,
    /// Only ids below this one (the next page of the list).
    pub before: Option<u64>,
    pub limit: usize,
}

impl Store {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            entries: Mutex::new(VecDeque::new()),
            capacity: capacity.max(1),
            next_id: AtomicU64::new(1),
            live: tokio::sync::broadcast::channel(64).0,
        }
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<Arc<Entry>>> {
        // Entries are pushed whole; a poisoned lock leaves the list consistent.
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn push(&self, entry: Arc<Entry>) {
        let mut entries = self.lock();
        while entries.len() >= self.capacity {
            entries.pop_front();
        }
        entries.push_back(Arc::clone(&entry));
        drop(entries);
        // No listener is not an error.
        let _ = self.live.send(entry);
    }

    pub(crate) fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Arc<Entry>> {
        self.live.subscribe()
    }

    pub(crate) fn get(&self, id: u64) -> Option<Arc<Entry>> {
        self.lock().iter().find(|e| e.id == id).cloned()
    }

    /// Newest first.
    pub(crate) fn list(&self, filter: &Filter) -> Vec<Arc<Entry>> {
        self.lock()
            .iter()
            .rev()
            .filter(|e| filter.before.is_none_or(|before| e.id < before))
            .filter(|e| {
                filter
                    .status_class
                    .is_none_or(|class| e.status / 100 == class)
            })
            .filter(|e| !filter.errors || e.status >= 400)
            .filter(|e| !filter.warned || !e.warnings.is_empty())
            .filter(|e| filter.path.as_deref().is_none_or(|p| e.path.contains(p)))
            .take(filter.limit)
            .cloned()
            .collect()
    }

    pub(crate) fn clear(&self) {
        self.lock().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::entry::Message;

    fn entry(store: &Store, path: &str, status: u16) -> Arc<Entry> {
        Arc::new(Entry {
            id: store.next_id(),
            at: chrono::Utc::now(),
            method: "GET".into(),
            path: path.into(),
            route: None,
            status,
            took: std::time::Duration::ZERO,
            request: Message::default(),
            response: Message::default(),
            steps: Vec::new(),
            queries: Vec::new(),
            queries_dropped: 0,
            logs: Vec::new(),
            logs_dropped: 0,
            error: None,
            warnings: Vec::new(),
        })
    }

    #[test]
    fn keeps_the_newest_and_filters() {
        let store = Store::new(3);
        for (path, status) in [("/a", 200), ("/b", 404), ("/c", 500), ("/d", 201)] {
            store.push(entry(&store, path, status));
        }
        let all = |f: Filter| {
            store
                .list(&f)
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(all(Filter { limit: 10, ..Filter::default() }), ["/d", "/c", "/b"]);
        assert_eq!(all(Filter { limit: 10, errors: true, ..Filter::default() }), ["/c", "/b"]);
        assert_eq!(all(Filter { limit: 10, status_class: Some(2), ..Filter::default() }), ["/d"]);
        assert_eq!(all(Filter { limit: 10, before: Some(4), ..Filter::default() }), ["/c", "/b"]);
        assert_eq!(all(Filter { limit: 1, ..Filter::default() }), ["/d"]);
        assert_eq!(all(Filter { limit: 10, path: Some("c".into()), ..Filter::default() }), ["/c"]);
        assert!(store.get(1).is_none(), "pushed out");
        store.clear();
        assert!(all(Filter { limit: 10, ..Filter::default() }).is_empty());
    }
}
