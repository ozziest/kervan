use super::{BulkEndpoint, BulkLimit, Endpoint, EndpointCommon, WriteEndpoint, WriteParts};
use crate::context::{AfterInsert, BeforeInsert};
use crate::form::Form;
use crate::hooks::{Event, Hook, Slot};
use crate::schema::{Column, Relation};
use crate::view::View;

/// `POST /{path}/bulk` `{"items": [{..}, {..}]}` → `201` + `{"data": [..]}`, the created rows in
/// the order of the items. Flow: `kervan::handlers::bulk_insert`.
///
/// All or none, always in one transaction: every item is checked first (fillable, rules, column
/// types, `.must_exist`), and one bad item writes nothing. The hooks are the ones `insert` takes
/// (`BeforeInsert`, `AfterInsert`) and run once per item, so one function serves both.
pub struct BulkInsert<S> {
    pub(crate) common: EndpointCommon<S, AfterInsert<S>>,
    pub(crate) form: Form,
    pub(crate) references: Vec<Relation>,
    pub(crate) timestamps: Option<(Column, Column)>,
    pub(crate) limit: BulkLimit,
    pub(crate) before_insert: Slot<BeforeInsert<S>>,
    pub(crate) after_insert: Slot<AfterInsert<S>>,
}

/// Starts a bulk insert endpoint.
pub(crate) fn bulk_insert<S: Send + Sync + 'static>() -> BulkInsert<S> {
    BulkInsert {
        common: EndpointCommon { transaction: true, ..EndpointCommon::default() },
        form: Form::new(),
        references: Vec::new(),
        timestamps: None,
        limit: BulkLimit::default(),
        before_insert: Slot::new("before_insert"),
        after_insert: Slot::new("after_insert"),
    }
}

impl<S: Send + Sync + 'static> BulkInsert<S> {
    /// The output shape of the returned rows (replaces; overrides `Resource::view`). Hooks still
    /// see the raw rows.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// Sets both columns of every item to the current time before `before_insert`.
    pub fn timestamps(&mut self, created: Column, updated: Column) -> &mut Self {
        self.timestamps = Some((created, updated));
        self
    }

    /// Awaited before each item's INSERT, once per item, after every item passed the checks.
    /// `Err` stops the request and nothing is written.
    pub fn before_insert(&mut self, hook: impl Hook<BeforeInsert<S>>) -> &mut Self {
        self.before_insert.push_hook(hook);
        self
    }

    /// Started before each item's INSERT, not awaited. Runs even if the request is rolled back later.
    pub fn before_insert_event(&mut self, event: impl Event<BeforeInsert<S>>) -> &mut Self {
        self.before_insert.push_event(event);
        self
    }

    /// Awaited after each item's INSERT (inside the transaction). `Err` stops the request and
    /// nothing is written.
    pub fn after_insert(&mut self, hook: impl Hook<AfterInsert<S>>) -> &mut Self {
        self.after_insert.push_hook(hook);
        self
    }

    /// Started after each item's INSERT, not awaited. Runs even if the request is rolled back
    /// later; use `after_commit_event` (once per item, after the commit) for irreversible work.
    pub fn after_insert_event(&mut self, event: impl Event<AfterInsert<S>>) -> &mut Self {
        self.after_insert.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for BulkInsert<S> {
    type State = S;
    type Final = AfterInsert<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterInsert<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> WriteEndpoint for BulkInsert<S> {
    fn write_parts(&mut self) -> WriteParts<'_> {
        WriteParts { form: &mut self.form, references: &mut self.references }
    }
}

impl<S: Send + Sync + 'static> BulkEndpoint for BulkInsert<S> {
    fn limit_mut(&mut self) -> &mut BulkLimit {
        &mut self.limit
    }
}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for BulkInsert<S> {}
