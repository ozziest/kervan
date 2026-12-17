//! What `.nested(..)` relations sent and wrote, as the parent's hooks read it.

use crate::record::Record;
use serde_json::Value;

/// One relation's body, as `before_insert` / `before_update` / `before_patch` see it.
#[derive(Clone, Debug)]
pub(crate) enum NestedPayload {
    /// Rows to create (one for has_one).
    Create(Vec<Record>),
    /// Keys of existing rows to link.
    Link(Vec<Value>),
}

pub(crate) type Sent = Vec<(&'static str, NestedPayload)>;
pub(crate) type Written = Vec<(&'static str, Vec<Record>)>;

pub(crate) fn rows<'a>(sent: &'a Sent, name: &str) -> &'a [Record] {
    match sent.iter().find(|(n, _)| *n == name) {
        Some((_, NestedPayload::Create(rows))) => rows,
        _ => &[],
    }
}

pub(crate) fn rows_mut<'a>(sent: &'a mut Sent, name: &str) -> Option<&'a mut Vec<Record>> {
    match sent.iter_mut().find(|(n, _)| *n == name) {
        Some((_, NestedPayload::Create(rows))) => Some(rows),
        _ => None,
    }
}

pub(crate) fn keys<'a>(sent: &'a Sent, name: &str) -> &'a [Value] {
    match sent.iter().find(|(n, _)| *n == name) {
        Some((_, NestedPayload::Link(keys))) => keys,
        _ => &[],
    }
}

pub(crate) fn written<'a>(written: &'a Written, name: &str) -> &'a [Record] {
    written
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, rows)| rows.as_slice())
        .unwrap_or(&[])
}
