use std::sync::Arc;

use super::EndpointInfo;
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::record::Record;

/// `before_insert`: the form is ready (fillable, validated, timestamps); nothing is written yet.
pub struct BeforeInsert<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    /// The values that will be inserted. Keys must be columns of the table.
    pub form: Record,
}

/// `after_insert`: the row is written (inside the transaction, if any).
pub struct AfterInsert<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub form: Record,
    /// The inserted row as stored, including database defaults.
    pub item: Record,
    /// The rows `.nested(..)` wrote, by relation name (read with `ctx.nested("author")`).
    pub(crate) nested: Vec<(&'static str, Vec<Record>)>,
}

impl<S: Send + Sync + 'static> Detach for BeforeInsert<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            form: self.form.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for AfterInsert<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            form: self.form.clone(),
            item: self.item.clone(),
            nested: self.nested.clone(),
        }
    }
}

impl<S> BeforeInsert<S> {
    /// For unit tests of hooks: no HTTP, and `db` connects only if a query runs.
    pub fn test(state: S, endpoint: EndpointInfo, form: Record) -> Self {
        Self { req: Request::test(), db: Db::lazy_for_tests(), state: Arc::new(state), endpoint, form }
    }

    pub(crate) fn into_after(self, item: Record, nested: Vec<(&'static str, Vec<Record>)>) -> AfterInsert<S> {
        AfterInsert {
            req: self.req,
            db: self.db,
            state: self.state,
            endpoint: self.endpoint,
            form: self.form,
            item,
            nested,
        }
    }
}

impl<S> AfterInsert<S> {
    /// For unit tests of hooks and events.
    pub fn test(state: S, endpoint: EndpointInfo, form: Record, item: Record) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            form,
            item,
            nested: Vec::new(),
        }
    }

    /// The rows a `.nested(..)` relation wrote in this request, as stored: the created or linked
    /// row of a `has_one`, the created rows of a `has_many`, the linked rows of a `through`.
    /// Empty when the body did not send the relation.
    pub fn nested(&self, name: &str) -> &[Record] {
        self.nested
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, rows)| rows.as_slice())
            .unwrap_or(&[])
    }

    /// For unit tests: the rows `ctx.nested(name)` returns.
    pub fn with_nested(mut self, name: &'static str, rows: Vec<Record>) -> Self {
        self.nested.push((name, rows));
        self
    }
}
