use super::{Endpoint, EndpointCommon, WriteEndpoint, WriteParts};
use crate::context::{AfterInsert, BeforeInsert};
use crate::form::Form;
use crate::hooks::{Event, Hook, Slot};
use crate::schema::{Column, Relation};
use crate::view::View;

/// `POST /{path}` → `201` + the created row. Flow: `kervan::handlers::insert`.
pub struct Insert<S> {
    pub(crate) common: EndpointCommon<S, AfterInsert<S>>,
    pub(crate) form: Form,
    pub(crate) references: Vec<Relation>,
    pub(crate) timestamps: Option<(Column, Column)>,
    pub(crate) before_insert: Slot<BeforeInsert<S>>,
    pub(crate) after_insert: Slot<AfterInsert<S>>,
}

/// Starts an insert endpoint.
pub(crate) fn insert<S: Send + Sync + 'static>() -> Insert<S> {
    Insert {
        common: EndpointCommon::default(),
        form: Form::new(),
        references: Vec::new(),
        timestamps: None,
        before_insert: Slot::new("before_insert"),
        after_insert: Slot::new("after_insert"),
    }
}

impl<S: Send + Sync + 'static> Insert<S> {
    /// The output shape of the returned rows (replaces; overrides `Resource::view`). Hooks still
    /// see the raw row.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// Sets both columns to the current time before `before_insert`.
    pub fn timestamps(&mut self, created: Column, updated: Column) -> &mut Self {
        self.timestamps = Some((created, updated));
        self
    }

    /// Awaited before the INSERT. `Err` stops the request.
    pub fn before_insert(&mut self, hook: impl Hook<BeforeInsert<S>>) -> &mut Self {
        self.before_insert.push_hook(hook);
        self
    }

    /// Started before the INSERT, not awaited. Runs even if the request is rolled back later.
    pub fn before_insert_event(&mut self, event: impl Event<BeforeInsert<S>>) -> &mut Self {
        self.before_insert.push_event(event);
        self
    }

    /// Awaited after the INSERT (inside the transaction, if any). `Err` stops the request.
    pub fn after_insert(&mut self, hook: impl Hook<AfterInsert<S>>) -> &mut Self {
        self.after_insert.push_hook(hook);
        self
    }

    /// Started after the INSERT, not awaited. Runs even if the request is rolled back later;
    /// use `after_commit_event` for mail, webhooks and other irreversible work.
    pub fn after_insert_event(&mut self, event: impl Event<AfterInsert<S>>) -> &mut Self {
        self.after_insert.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for Insert<S> {
    type State = S;
    type Final = AfterInsert<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterInsert<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> WriteEndpoint for Insert<S> {
    fn write_parts(&mut self) -> WriteParts<'_> {
        WriteParts { form: &mut self.form, references: &mut self.references }
    }
}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for Insert<S> {}
