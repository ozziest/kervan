use super::{Endpoint, EndpointCommon};
use crate::context::{CursorResult, ListQuery};
use crate::hooks::{Event, Hook, Slot};
use crate::query::{Order, PerPage, QueryRules};
use crate::schema::Column;
use crate::view::View;

/// `GET /{path}` → `200` + `{ data, pagination: { perPage, next, previous, hasNext, hasPrevious } }`.
/// Keyset pagination: `?after=<next>` and `?before=<previous>` walk the list, `?last=true` opens
/// the last page. No `COUNT(*)`, no OFFSET: every page costs the same, and rows inserted while a
/// client scrolls do not shift its pages. Flow: `kervan::handlers::cursor_paginate`.
///
/// `.order([..])` is required (`KERVAN-E080`); the primary key is always added last, so the
/// order is total. Cursors are signed with `Api::cursor_secret(..)` (`KERVAN-E081`).
pub struct CursorPaginate<S> {
    pub(crate) common: EndpointCommon<S, CursorResult<S>>,
    pub(crate) query: QueryRules,
    pub(crate) per_page: PerPage,
    pub(crate) before_query: Slot<ListQuery<S>>,
    pub(crate) after_query: Slot<CursorResult<S>>,
    /// Set by `Api::build()` from `Api::cursor_secret(..)`.
    pub(crate) key: Option<crate::query::cursor::CursorKey>,
}

/// Starts a cursor paginate endpoint (`Resource::cursor_paginate`).
pub(crate) fn cursor_paginate<S: Send + Sync + 'static>(per_page: PerPage) -> CursorPaginate<S> {
    CursorPaginate {
        common: EndpointCommon::default(),
        query: QueryRules::default(),
        per_page,
        before_query: Slot::new("before_query"),
        after_query: Slot::new("after_query"),
        key: None,
    }
}

impl<S: Send + Sync + 'static> CursorPaginate<S> {
    /// The order of the list (replaces): `.order([desc(CREATED_AT)])`. Required. The primary key
    /// is added last. NULLs come last in both directions, as everywhere in Kervan.
    pub fn order(&mut self, order: impl IntoIterator<Item = (Column, Order)>) -> &mut Self {
        self.query.default_sort = order.into_iter().collect();
        self
    }

    /// `?sort=title,-published_at` may use these columns instead of `.order(..)` (appends). A
    /// cursor belongs to the order it was made in: sent with another `sort` it is a
    /// `400 page.cursor`, so a client that changes the order starts from the first page.
    pub fn sortable(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        self.query.add_sort_by(columns);
        self
    }

    /// The output shape of the returned rows (replaces; overrides `Resource::view`). Hooks still
    /// see the raw row.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// The page size when the client sends no `per_page` (replaces the default of the
    /// `PerPage` given to `cursor_paginate(..)`).
    pub fn per_page(&mut self, default: u64) -> &mut Self {
        self.per_page.default = default;
        self
    }

    /// The largest `per_page` the client may ask for.
    pub fn max_per_page(&mut self, max: u64) -> &mut Self {
        self.per_page.max = max;
        self
    }

    /// Awaited before the query runs; can narrow `ctx.query`. `ctx.page` is `None` here (the
    /// page is set by the cursor, not by a number).
    pub fn before_query(&mut self, hook: impl Hook<ListQuery<S>>) -> &mut Self {
        self.before_query.push_hook(hook);
        self
    }

    pub fn before_query_event(&mut self, event: impl Event<ListQuery<S>>) -> &mut Self {
        self.before_query.push_event(event);
        self
    }

    /// Awaited after the page is loaded; can change `ctx.result` (the cursors are already made).
    pub fn after_query(&mut self, hook: impl Hook<CursorResult<S>>) -> &mut Self {
        self.after_query.push_hook(hook);
        self
    }

    pub fn after_query_event(&mut self, event: impl Event<CursorResult<S>>) -> &mut Self {
        self.after_query.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for CursorPaginate<S> {
    type State = S;
    type Final = CursorResult<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, CursorResult<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> super::ReadEndpoint for CursorPaginate<S> {
    fn query_rules_mut(&mut self) -> &mut QueryRules {
        &mut self.query
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for CursorPaginate<S> {}
