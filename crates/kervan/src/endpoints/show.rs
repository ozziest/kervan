use super::{Endpoint, EndpointCommon};
use crate::context::{ShowQuery, ShowResult};
use crate::hooks::{Event, Hook, Slot};
use crate::query::QueryRules;
use crate::view::View;

/// `GET /{path}/{id}` → `200` + the row. Flow: `kervan::handlers::show`.
pub struct Show<S> {
    pub(crate) common: EndpointCommon<S, ShowResult<S>>,
    pub(crate) query: QueryRules,
    pub(crate) before_query: Slot<ShowQuery<S>>,
    pub(crate) after_query: Slot<ShowResult<S>>,
}

/// Starts a show endpoint.
pub(crate) fn show<S: Send + Sync + 'static>() -> Show<S> {
    Show {
        common: EndpointCommon::default(),
        query: QueryRules::default(),
        before_query: Slot::new("before_query"),
        after_query: Slot::new("after_query"),
    }
}

impl<S: Send + Sync + 'static> Show<S> {
    /// The output shape of the returned rows (replaces; overrides `Resource::view`). Hooks still
    /// see the raw row.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// Awaited before the query runs; can narrow `ctx.query` (a narrowed-away row is a 404).
    pub fn before_query(&mut self, hook: impl Hook<ShowQuery<S>>) -> &mut Self {
        self.before_query.push_hook(hook);
        self
    }

    pub fn before_query_event(&mut self, event: impl Event<ShowQuery<S>>) -> &mut Self {
        self.before_query.push_event(event);
        self
    }

    /// Awaited after the row was found; can change `ctx.item`.
    pub fn after_query(&mut self, hook: impl Hook<ShowResult<S>>) -> &mut Self {
        self.after_query.push_hook(hook);
        self
    }

    pub fn after_query_event(&mut self, event: impl Event<ShowResult<S>>) -> &mut Self {
        self.after_query.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for Show<S> {
    type State = S;
    type Final = ShowResult<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, ShowResult<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> super::ReadEndpoint for Show<S> {
    fn query_rules_mut(&mut self) -> &mut QueryRules {
        &mut self.query
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for Show<S> {}
