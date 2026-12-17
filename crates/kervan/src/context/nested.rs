use std::sync::Arc;

use super::{EndpointInfo, NestedPayload};
use crate::db::Db;
use crate::error::{ApiError, Halt};
use crate::hooks::Detach;
use crate::http::Request;
use crate::i18n::Message;
use crate::policy::Action;
use crate::record::Record;
use crate::schema::Column;

/// `Nested::before_each`: one related row, just before it is written. Everything Kervan sets is
/// already in `row`: the client's columns, the parent link, the relation's fixed columns,
/// `.timestamps(..)`, `.key(..)`, `.position(..)`. The hook may change any column of it.
///
/// For a `through` relation the row is the **pivot** row (`task_residents`), not the linked one.
pub struct NestedRow<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    /// `Action::Create` on insert, `Action::Update` on update and patch.
    pub action: Action,
    /// The relation's name (the body key).
    pub name: &'static str,
    /// The row's place in the body list (0 for a `has_one`).
    pub index: usize,
    /// `has_many` / `through`: the parent row as stored. `has_one`: the parent form (the parent
    /// is not written yet).
    pub parent: Record,
    /// The row that will be inserted.
    pub row: Record,
}

/// `Nested::before_write` and `Nested::after_write`: all rows of one relation at once.
///
/// - `before_write`: the rows that will be inserted, in body order, after every `before_each`.
///   The hook may change, reorder, add or remove rows (keys are already generated, so one row can
///   point at another).
/// - `after_write`: the rows as stored (for `through`: the pivot rows).
pub struct NestedRows<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    /// `Action::Create` on insert, `Action::Update` on update and patch.
    pub action: Action,
    /// The relation's name (the body key).
    pub name: &'static str,
    /// As in [`NestedRow::parent`].
    pub parent: Record,
    pub rows: Vec<Record>,
}

impl<S> NestedRow<S> {
    /// A `400 validation` error on this row's field, under its full path (`checklist.2.label`).
    /// Return it from the hook: `return Err(ctx.field_error(items::LABEL, "label.taken", "Taken."))`.
    pub fn field_error(&self, column: Column, code: &'static str, text: impl Into<String>) -> Halt {
        let path = format!("{}.{}.{}", self.name, self.index, column.name);
        ApiError::validation(vec![(path, vec![Message::custom(code, text)])]).into()
    }

    /// For unit tests: the same context, as an update or patch would pass it.
    pub fn on_update(mut self) -> Self {
        self.action = Action::Update;
        self
    }

    /// For unit tests of hooks: no HTTP, and `db` connects only if a query runs.
    pub fn test(
        state: S,
        endpoint: EndpointInfo,
        name: &'static str,
        index: usize,
        parent: Record,
        row: Record,
    ) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            action: Action::Create,
            name,
            index,
            parent,
            row,
        }
    }
}

impl<S> NestedRows<S> {
    /// A `400 validation` error on the relation's body key (`checklist`).
    pub fn field_error(&self, code: &'static str, text: impl Into<String>) -> Halt {
        ApiError::validation(vec![(self.name.to_string(), vec![Message::custom(code, text)])]).into()
    }

    /// For unit tests: the same context, as an update or patch would pass it.
    pub fn on_update(mut self) -> Self {
        self.action = Action::Update;
        self
    }

    /// For unit tests of hooks: no HTTP, and `db` connects only if a query runs.
    pub fn test(state: S, endpoint: EndpointInfo, name: &'static str, parent: Record, rows: Vec<Record>) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            action: Action::Create,
            name,
            parent,
            rows,
        }
    }
}

impl<S: Send + Sync + 'static> Detach for NestedRow<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            action: self.action,
            name: self.name,
            index: self.index,
            parent: self.parent.clone(),
            row: self.row.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for NestedRows<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            action: self.action,
            name: self.name,
            parent: self.parent.clone(),
            rows: self.rows.clone(),
        }
    }
}

/// `Nested::input(hook)`: the relation's body value in the app's own shape. Kervan has already
/// turned it into `T` (a `serde` struct; a value that does not fit is a `400 validation` on the
/// body key). The hook says what to write with `ctx.create(rows)` (create modes) or
/// `ctx.link(keys)` (link modes), and may set parent columns in `ctx.parent`.
///
/// The rows and keys then go through every usual step: shape and `.max_items(n)`, rules and
/// column types, the related table's policy, the link check, `.key`, `.position`, the row hooks.
pub struct NestedInput<S, T> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    /// `Action::Create` on insert, `Action::Update` on update and patch.
    pub action: Action,
    /// The body key (the relation's name, or `.body_key(..)`).
    pub name: &'static str,
    /// The body value, as `T`.
    pub body: T,
    /// The parent form (fillable values of the parent row). Columns set here are written with
    /// the parent row.
    pub parent: Record,
    pub(crate) output: Option<NestedPayload>,
}

impl<S, T> NestedInput<S, T> {
    /// Rows to create (has_one: exactly one). Any column of the related table; Kervan still
    /// checks the rules, the column types and the related table's policy.
    pub fn create(&mut self, rows: Vec<Record>) {
        self.output = Some(NestedPayload::Create(rows));
    }

    /// Keys of existing rows to link (has_one: exactly one). Each must be a row the client may
    /// see; duplicates count once.
    pub fn link<K: Into<serde_json::Value>>(&mut self, keys: impl IntoIterator<Item = K>) {
        self.output = Some(NestedPayload::Link(keys.into_iter().map(Into::into).collect()));
    }

    /// A `400 validation` error on the relation's body key.
    pub fn field_error(&self, code: &'static str, text: impl Into<String>) -> Halt {
        ApiError::validation(vec![(self.name.to_string(), vec![Message::custom(code, text)])]).into()
    }

    /// For unit tests of hooks: no HTTP, and `db` connects only if a query runs.
    pub fn test(state: S, endpoint: EndpointInfo, name: &'static str, body: T, parent: Record) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            action: Action::Create,
            name,
            body,
            parent,
            output: None,
        }
    }

    /// For unit tests: the rows `ctx.create(..)` gave (empty when none).
    pub fn created(&self) -> &[Record] {
        match &self.output {
            Some(NestedPayload::Create(rows)) => rows,
            _ => &[],
        }
    }

    /// For unit tests: the keys `ctx.link(..)` gave (empty when none).
    pub fn linked(&self) -> &[serde_json::Value] {
        match &self.output {
            Some(NestedPayload::Link(keys)) => keys,
            _ => &[],
        }
    }
}
