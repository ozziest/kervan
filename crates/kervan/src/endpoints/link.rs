use super::{Endpoint, EndpointCommon, Invalidation};
use crate::context::{AfterLink, BeforeLink};
use crate::hooks::{Event, Hook, Slot};

/// Which of the three link endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAction {
    /// `POST /{path}` `{"ids": [..]}`: links these rows to the parent; already linked ones are
    /// left as they are.
    Attach,
    /// `DELETE /{path}/{id}`: removes the link to this row (the row itself stays).
    Detach,
    /// `PUT /{path}` `{"ids": [..]}`: the parent's links become exactly these rows.
    Sync,
}

/// Default most ids in one `attach` or `sync` body.
pub(crate) const DEFAULT_MAX_IDS: usize = 100;

/// `attach`, `detach` or `sync` of a resource opened with `Resource::through(..)`:
/// `/students/{student_id}/courses` writes rows of the pivot table (`enrollments`), never rows of
/// `courses` or `students`. Flow: `kervan::handlers::link`. Always one transaction.
pub struct Link<S> {
    pub(crate) action: LinkAction,
    pub(crate) common: EndpointCommon<S, AfterLink<S>>,
    pub(crate) before_link: Slot<BeforeLink<S>>,
    pub(crate) after_link: Slot<AfterLink<S>>,
    pub(crate) max_ids: usize,
}

/// Starts a link endpoint.
pub(crate) fn link<S: Send + Sync + 'static>(action: LinkAction) -> Link<S> {
    Link {
        action,
        common: EndpointCommon { transaction: true, ..EndpointCommon::default() },
        before_link: Slot::new("before_link"),
        after_link: Slot::new("after_link"),
        max_ids: DEFAULT_MAX_IDS,
    }
}

impl<S: Send + Sync + 'static> Link<S> {
    pub fn action(&self) -> LinkAction {
        self.action
    }

    /// Most ids one `attach` or `sync` body may hold (default 100, 1 to 1000; KERVAN-E091).
    /// More is a 400 `link.too_many`.
    pub fn max_ids(&mut self, n: usize) -> &mut Self {
        self.max_ids = n;
        self
    }

    /// Awaited before anything is written, with the current and the coming links (`BeforeLink`).
    /// `Err` stops the request: the place for rules like "at most 5 courses".
    pub fn before_link(&mut self, hook: impl Hook<BeforeLink<S>>) -> &mut Self {
        self.before_link.push_hook(hook);
        self
    }

    pub fn before_link_event(&mut self, event: impl Event<BeforeLink<S>>) -> &mut Self {
        self.before_link.push_event(event);
        self
    }

    /// Awaited after the pivot rows were written (inside the transaction).
    pub fn after_link(&mut self, hook: impl Hook<AfterLink<S>>) -> &mut Self {
        self.after_link.push_hook(hook);
        self
    }

    /// Runs even if the request is rolled back later; use `after_commit_event` for irreversible work.
    pub fn after_link_event(&mut self, event: impl Event<AfterLink<S>>) -> &mut Self {
        self.after_link.push_event(event);
        self
    }

    /// After a successful request (and its commit), every tagged cache entry that read the
    /// pivot table, the parent's table or this resource's table is removed.
    pub fn invalidate_cache(&mut self) -> &mut Self {
        self.common.invalidation = Invalidation::Clear;
        self
    }

    /// Says on purpose that this endpoint leaves the cache as it is, and why. Silences
    /// `KERVAN-E043`.
    pub fn skip_cache_invalidation(&mut self, why: &'static str) -> &mut Self {
        self.common.invalidation = Invalidation::Skip(why);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for Link<S> {
    type State = S;
    type Final = AfterLink<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterLink<S>> {
        &mut self.common
    }
}
