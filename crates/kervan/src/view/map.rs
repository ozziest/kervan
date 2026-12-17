use std::sync::Arc;

use crate::error::Halt;
use crate::http::Request;
use crate::record::Record;

type MapFn = dyn Fn(Record, &Request) -> Result<Record, Halt> + Send + Sync;

/// A function that reshapes one output row: `fn(Record, &Request) -> Result<Record, Halt>`.
/// Synchronous on purpose: it formats, it does not query. Any such named function is one.
#[derive(Clone)]
pub struct RecordMap {
    f: Arc<MapFn>,
    name: &'static str,
}

impl RecordMap {
    pub fn new<F>(f: F) -> Self
    where
        F: Fn(Record, &Request) -> Result<Record, Halt> + Send + Sync + 'static,
    {
        Self { f: Arc::new(f), name: std::any::type_name::<F>() }
    }

    /// The function's full path, for `--explain`.
    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn apply(&self, record: Record, req: &Request) -> Result<Record, Halt> {
        (self.f)(record, req)
    }
}

impl std::fmt::Debug for RecordMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}
