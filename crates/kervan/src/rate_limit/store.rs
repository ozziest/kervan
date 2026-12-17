use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Keys kept before expired windows are swept; past it, the oldest windows are dropped too, so
/// many distinct clients cannot grow memory without bound.
const MAX_KEYS: usize = 100_000;

/// Fixed-window counters: key → (window start, count).
#[derive(Debug, Default)]
pub(crate) struct Store {
    windows: Mutex<HashMap<String, (Instant, u64)>>,
}

/// The result of counting one request.
pub(crate) struct Hit {
    pub count: u64,
    /// Time until the window resets.
    pub resets_in: Duration,
}

impl Store {
    pub fn hit(&self, key: String, window: Duration, now: Instant) -> Hit {
        // The lock is never held across an await; a poisoned lock only means a panic elsewhere
        // mid-update, and the counters are still usable.
        let mut windows = self
            .windows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if windows.len() >= MAX_KEYS && !windows.contains_key(&key) {
            windows.retain(|_, (start, _)| now.duration_since(*start) < window);
            if windows.len() >= MAX_KEYS {
                let oldest = windows
                    .iter()
                    .min_by_key(|(_, (start, _))| *start)
                    .map(|(k, _)| k.clone());
                if let Some(oldest) = oldest {
                    windows.remove(&oldest);
                }
            }
        }
        let entry = windows.entry(key).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        entry.1 = entry.1.saturating_add(1);
        Hit { count: entry.1, resets_in: window.saturating_sub(now.duration_since(entry.0)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_per_window() {
        let store = Store::default();
        let start = Instant::now();
        let window = Duration::from_secs(60);
        assert_eq!(store.hit("a".into(), window, start).count, 1);
        assert_eq!(
            store
                .hit("a".into(), window, start + Duration::from_secs(1))
                .count,
            2
        );
        assert_eq!(store.hit("b".into(), window, start).count, 1, "per key");
        let next = store.hit("a".into(), window, start + Duration::from_secs(60));
        assert_eq!((next.count, next.resets_in), (1, window), "a new window");
    }
}
