use super::{Endpoint, EndpointCommon, Nested, WriteEndpoint, WriteParts};
use crate::context::{AfterUpdate, BeforeUpdate, FoundItem, ItemQuery};
use crate::form::Form;
use crate::hooks::{Event, Hook, Slot};
use crate::schema::{Column, Relation};
use crate::view::View;

/// `PATCH /{path}/{id}` → `200` + the updated row. Flow: `kervan::handlers::patch`.
///
/// Like `update`, but the rules run on the current row merged with the sent fields, so a
/// `required` field does not have to be sent again. Only the sent fillable fields are written.
pub struct Patch<S> {
    pub(crate) common: EndpointCommon<S, AfterUpdate<S>>,
    pub(crate) form: Form,
    pub(crate) references: Vec<Relation>,
    pub(crate) touch: Option<Column>,
    pub(crate) before_query: Slot<ItemQuery<S>>,
    pub(crate) after_query: Slot<FoundItem<S>>,
    pub(crate) before_patch: Slot<BeforeUpdate<S>>,
    pub(crate) after_patch: Slot<AfterUpdate<S>>,
    /// `.nested(..)`, in order.
    pub(crate) nested: Vec<Nested<S>>,
    /// Every table's policy, set by `Api::build()` (see `Insert::nested_policies`).
    pub(crate) nested_policies: crate::policy::Policies,
}

/// Starts a patch endpoint.
pub(crate) fn patch<S: Send + Sync + 'static>() -> Patch<S> {
    Patch {
        common: EndpointCommon::default(),
        form: Form::new(),
        references: Vec::new(),
        touch: None,
        before_query: Slot::new("before_query"),
        after_query: Slot::new("after_query"),
        before_patch: Slot::new("before_patch"),
        after_patch: Slot::new("after_patch"),
        nested: Vec::new(),
        nested_policies: crate::policy::Policies::default(),
    }
}

impl<S: Send + Sync + 'static> Patch<S> {
    /// The output shape of the returned rows (replaces; overrides `Resource::view`). Hooks still
    /// see the raw row.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// Sets the column to the current time before `before_patch`.
    pub fn touch(&mut self, column: Column) -> &mut Self {
        self.touch = Some(column);
        self
    }

    /// Writes a relation in the same request (appends), like `insert().nested(..)`. A has_many
    /// or through relation says what happens to the stored rows: `.replace()`, `.append()` or
    /// (has_many) `.sync()`. A relation the body does not send is left as it is. The endpoint then
    /// always runs in one transaction.
    pub fn nested(&mut self, nested: Nested<S>) -> &mut Self {
        self.nested.push(nested);
        self
    }

    /// Awaited before the item is looked up; can narrow `ctx.query`.
    pub fn before_query(&mut self, hook: impl Hook<ItemQuery<S>>) -> &mut Self {
        self.before_query.push_hook(hook);
        self
    }

    pub fn before_query_event(&mut self, event: impl Event<ItemQuery<S>>) -> &mut Self {
        self.before_query.push_event(event);
        self
    }

    /// Awaited after the item was found, before the form is read.
    pub fn after_query(&mut self, hook: impl Hook<FoundItem<S>>) -> &mut Self {
        self.after_query.push_hook(hook);
        self
    }

    pub fn after_query_event(&mut self, event: impl Event<FoundItem<S>>) -> &mut Self {
        self.after_query.push_event(event);
        self
    }

    /// Awaited before the UPDATE. `ctx.form` holds only the sent fields. `Err` stops the request.
    pub fn before_patch(&mut self, hook: impl Hook<BeforeUpdate<S>>) -> &mut Self {
        self.before_patch.push_hook(hook);
        self
    }

    pub fn before_patch_event(&mut self, event: impl Event<BeforeUpdate<S>>) -> &mut Self {
        self.before_patch.push_event(event);
        self
    }

    /// Awaited after the UPDATE (inside the transaction, if any).
    pub fn after_patch(&mut self, hook: impl Hook<AfterUpdate<S>>) -> &mut Self {
        self.after_patch.push_hook(hook);
        self
    }

    /// Runs even if the request is rolled back later; use `after_commit_event` for irreversible work.
    pub fn after_patch_event(&mut self, event: impl Event<AfterUpdate<S>>) -> &mut Self {
        self.after_patch.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for Patch<S> {
    type State = S;
    type Final = AfterUpdate<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterUpdate<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> WriteEndpoint for Patch<S> {
    fn write_parts(&mut self) -> WriteParts<'_> {
        WriteParts { form: &mut self.form, references: &mut self.references }
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for Patch<S> {}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for Patch<S> {}
