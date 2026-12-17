use super::{BulkEndpoint, BulkLimit, Endpoint, EndpointCommon, WriteEndpoint, WriteParts};
use crate::context::{AfterUpdate, BeforeUpdate};
use crate::form::Form;
use crate::hooks::{Event, Hook, Slot};
use crate::schema::{Column, Relation};
use crate::view::View;

/// `PATCH /{path}/bulk` `{"ids": [1, 2], "set": {"active": false}}` → `200` + `{"data": [..]}`,
/// the updated rows in the order of the ids. Flow: `kervan::handlers::bulk_patch`.
///
/// All or none, always in one transaction. The rows are found like `patch` finds one (parent,
/// `where_eq`, row scope, soft delete); an id that is not found is a `404` naming the missing ids,
/// and nothing is written. The rules run on each stored row with `set` on top. The hooks are the
/// ones `patch` takes (`BeforeUpdate`, `AfterUpdate`) and run once per row, each seeing its own
/// stored row.
pub struct BulkPatch<S> {
    pub(crate) common: EndpointCommon<S, AfterUpdate<S>>,
    pub(crate) form: Form,
    pub(crate) references: Vec<Relation>,
    pub(crate) touch: Option<Column>,
    pub(crate) limit: BulkLimit,
    /// `delete_where` / `patch_where`: the rows come from `?q=`, not from ids.
    pub(crate) select: super::WhereRules,
    pub(crate) before_patch: Slot<BeforeUpdate<S>>,
    pub(crate) after_patch: Slot<AfterUpdate<S>>,
}

/// Starts a bulk patch endpoint.
pub(crate) fn bulk_patch<S: Send + Sync + 'static>() -> BulkPatch<S> {
    BulkPatch {
        common: EndpointCommon { transaction: true, ..EndpointCommon::default() },
        form: Form::new(),
        references: Vec::new(),
        touch: None,
        limit: BulkLimit::default(),
        select: super::WhereRules::default(),
        before_patch: Slot::new("before_patch"),
        after_patch: Slot::new("after_patch"),
    }
}

impl<S: Send + Sync + 'static> BulkPatch<S> {
    /// The output shape of the returned rows (replaces; overrides `Resource::view`).
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// Sets the column to the current time on every row before `before_patch`.
    pub fn touch(&mut self, column: Column) -> &mut Self {
        self.touch = Some(column);
        self
    }

    /// Awaited before each row's UPDATE, once per row: `ctx.item` is that row as stored,
    /// `ctx.form` the fields from `set`. `Err` stops the request and nothing is written.
    pub fn before_patch(&mut self, hook: impl Hook<BeforeUpdate<S>>) -> &mut Self {
        self.before_patch.push_hook(hook);
        self
    }

    pub fn before_patch_event(&mut self, event: impl Event<BeforeUpdate<S>>) -> &mut Self {
        self.before_patch.push_event(event);
        self
    }

    /// Awaited after each row's UPDATE (inside the transaction).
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

impl<S: Send + Sync + 'static> Endpoint for BulkPatch<S> {
    type State = S;
    type Final = AfterUpdate<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterUpdate<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> WriteEndpoint for BulkPatch<S> {
    fn write_parts(&mut self) -> WriteParts<'_> {
        WriteParts { form: &mut self.form, references: &mut self.references }
    }
}

impl<S: Send + Sync + 'static> BulkEndpoint for BulkPatch<S> {
    fn limit_mut(&mut self) -> &mut BulkLimit {
        &mut self.limit
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for BulkPatch<S> {}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for BulkPatch<S> {}

impl<S: Send + Sync + 'static> super::FilteredEndpoint for BulkPatch<S> {
    fn where_rules_mut(&mut self) -> &mut super::WhereRules {
        &mut self.select
    }
}
