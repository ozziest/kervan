//! `Store::memory()`: a list in this process.

use std::sync::{Arc, Mutex, MutexGuard};

use super::{Entry, Kind};
use crate::error::Halt;

#[derive(Default)]
pub(crate) struct Entries(Vec<Entry>);

pub(super) fn lock(entries: &Arc<Mutex<Entries>>) -> Result<MutexGuard<'_, Entries>, Halt> {
    entries
        .lock()
        .map_err(|_| Halt::internal("the memory auth store was poisoned by a panic"))
}

impl Entries {
    pub fn insert(&mut self, entry: Entry) -> Result<(), Halt> {
        // Expired entries go when new ones come, so the list does not grow forever.
        self.0.retain(|e| !e.expired());
        if self.0.iter().any(|e| e.hash == entry.hash) {
            return Err(Halt::internal("an auth token digest is already stored"));
        }
        self.0.push(entry);
        Ok(())
    }

    pub fn find(&self, kind: Kind, hash: &str) -> Option<Entry> {
        self.0
            .iter()
            .find(|e| e.kind == kind && e.hash == hash)
            .cloned()
    }

    pub fn consume(&mut self, kind: Kind, hash: &str) -> bool {
        match self
            .0
            .iter_mut()
            .find(|e| e.kind == kind && e.hash == hash && e.used_at.is_none())
        {
            Some(entry) => {
                entry.used_at = Some(crate::value::now());
                true
            }
            None => false,
        }
    }

    pub fn delete(&mut self, remove: impl Fn(&Entry) -> bool) {
        self.0.retain(|e| !remove(e));
    }

    pub fn list(&self, keep: impl Fn(&Entry) -> bool) -> Vec<Entry> {
        self.0.iter().filter(|e| keep(e)).cloned().collect()
    }
}
