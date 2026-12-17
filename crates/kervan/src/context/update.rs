use std::sync::Arc;

use super::sent::{self, Sent, Written};
use super::{EndpointInfo, FoundItem};
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::record::Record;

/// `before_update`: `item` is the current row, `form` the values that will be written.
pub struct BeforeUpdate<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub item: Record,
    pub form: Record,
    /// What the body sent for each `.nested(..)` relation (`ctx.nested_rows(..)`).
    pub(crate) nested_input: Sent,
}

/// `after_update`: `item` is the row as stored after the update.
pub struct AfterUpdate<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub item: Record,
    pub form: Record,
    /// The rows `.nested(..)` wrote (`ctx.nested(..)`) and removed (`ctx.removed(..)`).
    pub(crate) nested: Written,
    pub(crate) removed: Written,
}

impl<S: Send + Sync + 'static> Detach for BeforeUpdate<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            item: self.item.clone(),
            form: self.form.clone(),
            nested_input: self.nested_input.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for AfterUpdate<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            item: self.item.clone(),
            form: self.form.clone(),
            nested: self.nested.clone(),
            removed: self.removed.clone(),
        }
    }
}

impl<S> FoundItem<S> {
    pub(crate) fn into_before_update(self, form: Record) -> BeforeUpdate<S> {
        BeforeUpdate {
            req: self.req,
            db: self.db,
            state: self.state,
            endpoint: self.endpoint,
            item: self.item,
            form,
            nested_input: Vec::new(),
        }
    }
}

impl<S> BeforeUpdate<S> {
    /// For unit tests of hooks.
    pub fn test(state: S, endpoint: EndpointInfo, item: Record, form: Record) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            item,
            form,
            nested_input: Vec::new(),
        }
    }

    pub(crate) fn into_after(self, item: Record) -> AfterUpdate<S> {
        AfterUpdate {
            req: self.req,
            db: self.db,
            state: self.state,
            endpoint: self.endpoint,
            item,
            form: self.form,
            nested: Vec::new(),
            removed: Vec::new(),
        }
    }

    /// The rows the body sent for a `.nested(..)` relation, validated, with only the client's
    /// columns (a `.sync()` row also has its key). Empty when the body did not send it, or when
    /// it links.
    pub fn nested_rows(&self, name: &str) -> &[Record] {
        sent::rows(&self.nested_input, name)
    }

    /// The same rows, to change before they are written. Rows added here skip the related
    /// table's policy and rules: they are the server's, not the client's.
    pub fn nested_rows_mut(&mut self, name: &str) -> Option<&mut Vec<Record>> {
        sent::rows_mut(&mut self.nested_input, name)
    }

    /// The keys the body sent to link for a `.nested(..)` relation (each one a row the client may
    /// see; duplicates removed). Empty when the body did not send it, or when it creates.
    pub fn nested_keys(&self, name: &str) -> &[serde_json::Value] {
        sent::keys(&self.nested_input, name)
    }

    /// For unit tests: what `nested_rows(name)` returns.
    pub fn with_nested_rows(mut self, name: &'static str, rows: Vec<Record>) -> Self {
        self.nested_input
            .push((name, sent::NestedPayload::Create(rows)));
        self
    }

    /// For unit tests: what `nested_keys(name)` returns.
    pub fn with_nested_keys(mut self, name: &'static str, keys: Vec<serde_json::Value>) -> Self {
        self.nested_input
            .push((name, sent::NestedPayload::Link(keys)));
        self
    }
}

impl<S> AfterUpdate<S> {
    /// The rows a `.nested(..)` relation wrote in this request, as stored (created, updated by
    /// `.sync()`, or linked). Empty when the body did not send the relation.
    pub fn nested(&self, name: &str) -> &[Record] {
        sent::written(&self.nested, name)
    }

    /// The stored rows `.replace()` / `.sync()` removed in this request (for `through` with
    /// `.pivot(..)`: the pivot rows). Empty otherwise.
    pub fn removed(&self, name: &str) -> &[Record] {
        sent::written(&self.removed, name)
    }

    /// For unit tests: the rows `ctx.nested(name)` returns.
    pub fn with_nested(mut self, name: &'static str, rows: Vec<Record>) -> Self {
        self.nested.push((name, rows));
        self
    }

    /// For unit tests: the rows `ctx.removed(name)` returns.
    pub fn with_removed(mut self, name: &'static str, rows: Vec<Record>) -> Self {
        self.removed.push((name, rows));
        self
    }
}
