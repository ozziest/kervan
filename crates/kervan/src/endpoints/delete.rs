use super::{Endpoint, EndpointCommon};
use crate::context::{AfterDelete, BeforeDelete, FoundItem, ItemQuery};
use crate::hooks::{Event, Hook, Slot};

/// `DELETE /{path}/{id}` → `204`. Flow: `kervan::handlers::delete`. Deletes the row, or with
/// `Resource::soft_delete(col)` sets `col = now()`; an already soft-deleted row is a 404.
pub struct Delete<S> {
    pub(crate) common: EndpointCommon<S, AfterDelete<S>>,
    pub(crate) before_query: Slot<ItemQuery<S>>,
    pub(crate) after_query: Slot<FoundItem<S>>,
    pub(crate) before_delete: Slot<BeforeDelete<S>>,
    pub(crate) after_delete: Slot<AfterDelete<S>>,
}

/// Starts a delete endpoint.
pub(crate) fn delete<S: Send + Sync + 'static>() -> Delete<S> {
    Delete {
        common: EndpointCommon::default(),
        before_query: Slot::new("before_query"),
        after_query: Slot::new("after_query"),
        before_delete: Slot::new("before_delete"),
        after_delete: Slot::new("after_delete"),
    }
}

impl<S: Send + Sync + 'static> Delete<S> {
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

impl<S: Send + Sync + 'static> Endpoint for Delete<S> {
    type State = S;
    type Final = AfterDelete<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterDelete<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for Delete<S> {}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for Delete<S> {}
