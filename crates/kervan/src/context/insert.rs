use std::sync::Arc;

use super::EndpointInfo;
use super::sent::{self, NestedPayload};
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
    /// What the body sent for each `.nested(..)` relation, parsed and validated (read with
    /// `ctx.nested_rows(..)` / `ctx.nested_keys(..)`).
    pub(crate) nested_input: Vec<(&'static str, NestedPayload)>,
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
            nested_input: self.nested_input.clone(),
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
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            form,
            nested_input: Vec::new(),
        }
    }

    /// The rows the body sent to create for a `.nested(..)` relation, validated, with only the
    /// client's columns (Kervan's own values and `before_each` come later). Empty when the body
    /// did not send the relation, or when it links.
    pub fn nested_rows(&self, name: &str) -> &[Record] {
        sent::rows(&self.nested_input, name)
    }

    /// The same rows, to change before they are written. Rows added here skip the related
    /// table's policy and rules: they are the server's, not the client's.
    pub fn nested_rows_mut(&mut self, name: &str) -> Option<&mut Vec<Record>> {
        sent::rows_mut(&mut self.nested_input, name)
    }

    /// The keys the body sent to link for a `.nested(..)` relation (every one is a row the client
    /// may see; duplicates removed). Empty when the body did not send it, or when it creates.
    pub fn nested_keys(&self, name: &str) -> &[serde_json::Value] {
        sent::keys(&self.nested_input, name)
    }

    /// For unit tests: what `nested_rows(name)` returns.
    pub fn with_nested_rows(mut self, name: &'static str, rows: Vec<Record>) -> Self {
        self.nested_input.push((name, NestedPayload::Create(rows)));
        self
    }

    /// For unit tests: what `nested_keys(name)` returns.
    pub fn with_nested_keys(mut self, name: &'static str, keys: Vec<serde_json::Value>) -> Self {
        self.nested_input.push((name, NestedPayload::Link(keys)));
        self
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
        sent::written(&self.nested, name)
    }

    /// For unit tests: the rows `ctx.nested(name)` returns.
    pub fn with_nested(mut self, name: &'static str, rows: Vec<Record>) -> Self {
        self.nested.push((name, rows));
        self
    }
}
