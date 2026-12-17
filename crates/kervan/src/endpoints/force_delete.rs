use super::{Endpoint, EndpointCommon};
use crate::context::{AfterDelete, BeforeDelete, FoundItem, ItemQuery};
use crate::hooks::{Event, Hook, Slot};

/// `DELETE /{path}/{id}/force` → `204`. Flow: `kervan::handlers::force_delete`. Deletes the row for
/// real, soft-deleted or not. Only on resources with `.soft_delete(..)` (`KERVAN-E013`). Same hook
/// contexts as `delete`, so the same hooks fit both.
pub struct ForceDelete<S> {
    pub(crate) common: EndpointCommon<S, AfterDelete<S>>,
    pub(crate) before_query: Slot<ItemQuery<S>>,
    pub(crate) after_query: Slot<FoundItem<S>>,
    pub(crate) before_delete: Slot<BeforeDelete<S>>,
    pub(crate) after_delete: Slot<AfterDelete<S>>,
}

/// Starts a force_delete endpoint.
pub(crate) fn force_delete<S: Send + Sync + 'static>() -> ForceDelete<S> {
    ForceDelete {
        common: EndpointCommon::default(),
        before_query: Slot::new("before_query"),
        after_query: Slot::new("after_query"),
        before_delete: Slot::new("before_delete"),
        after_delete: Slot::new("after_delete"),
    }
}

impl<S: Send + Sync + 'static> ForceDelete<S> {
    /// Awaited before the item is looked up; can narrow `ctx.query`.
    pub fn before_query(&mut self, hook: impl Hook<ItemQuery<S>>) -> &mut Self {
        self.before_query.push_hook(hook);
        self
    }

    pub fn before_query_event(&mut self, event: impl Event<ItemQuery<S>>) -> &mut Self {
        self.before_query.push_event(event);
        self
    }

    pub fn after_query(&mut self, hook: impl Hook<FoundItem<S>>) -> &mut Self {
        self.after_query.push_hook(hook);
        self
    }

    pub fn after_query_event(&mut self, event: impl Event<FoundItem<S>>) -> &mut Self {
        self.after_query.push_event(event);
        self
    }

    /// Awaited before the DELETE. `Err` stops the request.
    pub fn before_delete(&mut self, hook: impl Hook<BeforeDelete<S>>) -> &mut Self {
        self.before_delete.push_hook(hook);
        self
    }

    pub fn before_delete_event(&mut self, event: impl Event<BeforeDelete<S>>) -> &mut Self {
        self.before_delete.push_event(event);
        self
    }

    /// Awaited after the DELETE (inside the transaction, if any).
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

impl<S: Send + Sync + 'static> Endpoint for ForceDelete<S> {
    type State = S;
    type Final = AfterDelete<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterDelete<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for ForceDelete<S> {}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for ForceDelete<S> {}
