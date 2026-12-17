use super::{BulkEndpoint, BulkLimit, Endpoint, EndpointCommon};
use crate::context::{AfterDelete, BeforeDelete};
use crate::hooks::{Event, Hook, Slot};

/// `DELETE /{path}/bulk` `{"ids": [1, 2, 3]}` → `200` + `{"deleted": 3}`. Flow:
/// `kervan::handlers::bulk_delete`.
///
/// All or none, always in one transaction. The rows are found like `delete` finds one; an id that
/// is not found (or already soft-deleted) is a `404` naming the missing ids, and nothing is
/// deleted. With `Resource::soft_delete(col)` each row gets `col = now()`. The hooks are the ones
/// `delete` takes (`BeforeDelete`, `AfterDelete`) and run once per row.
///
/// `Resource::bulk_force_delete()` gives the same type for `DELETE /{path}/bulk/force`: it finds
/// soft-deleted rows too and deletes every row for real. Like `force_delete`, it needs
/// `.soft_delete(..)` (`KERVAN-E013`).
pub struct BulkDelete<S> {
    pub(crate) common: EndpointCommon<S, AfterDelete<S>>,
    pub(crate) limit: BulkLimit,
    /// `delete_where` / `patch_where`: the rows come from `?q=`, not from ids.
    pub(crate) select: super::WhereRules,
    pub(crate) before_delete: Slot<BeforeDelete<S>>,
    pub(crate) after_delete: Slot<AfterDelete<S>>,
    /// `true` for bulk_force_delete: finds soft-deleted rows and always runs a real DELETE.
    pub(crate) force: bool,
}

/// Starts a bulk delete endpoint; `force` for bulk_force_delete.
pub(crate) fn bulk_delete<S: Send + Sync + 'static>(force: bool) -> BulkDelete<S> {
    BulkDelete {
        common: EndpointCommon { transaction: true, ..EndpointCommon::default() },
        limit: BulkLimit::default(),
        select: super::WhereRules::default(),
        before_delete: Slot::new("before_delete"),
        after_delete: Slot::new("after_delete"),
        force,
    }
}

impl<S: Send + Sync + 'static> BulkDelete<S> {
    /// Awaited before each row's DELETE, once per row. `Err` stops the request and nothing is deleted.
    pub fn before_delete(&mut self, hook: impl Hook<BeforeDelete<S>>) -> &mut Self {
        self.before_delete.push_hook(hook);
        self
    }

    pub fn before_delete_event(&mut self, event: impl Event<BeforeDelete<S>>) -> &mut Self {
        self.before_delete.push_event(event);
        self
    }

    /// Awaited after each row's DELETE (inside the transaction).
    pub fn after_delete(&mut self, hook: impl Hook<AfterDelete<S>>) -> &mut Self {
        self.after_delete.push_hook(hook);
        self
    }

    /// Runs even if the request is rolled back later; use `after_commit_event` for irreversible work.
    pub fn after_delete_event(&mut self, event: impl Event<AfterDelete<S>>) -> &mut Self {
        self.after_delete.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for BulkDelete<S> {
    type State = S;
    type Final = AfterDelete<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterDelete<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> BulkEndpoint for BulkDelete<S> {
    fn limit_mut(&mut self) -> &mut BulkLimit {
        &mut self.limit
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for BulkDelete<S> {}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for BulkDelete<S> {}

impl<S: Send + Sync + 'static> super::FilteredEndpoint for BulkDelete<S> {
    fn where_rules_mut(&mut self) -> &mut super::WhereRules {
        &mut self.select
    }
}
