use super::{Endpoint, EndpointCommon};
use crate::context::{ListQuery, PageResult};
use crate::hooks::{Event, Hook, Slot};
use crate::query::PerPage;
use crate::query::{Order, QueryRules};
use crate::schema::Column;
use crate::view::View;

/// `GET /{path}` → `200` + `{ data, pagination }`. Flow: `kervan::handlers::paginate`.
/// Rows are ordered by primary key.
pub struct Paginate<S> {
    pub(crate) common: EndpointCommon<S, PageResult<S>>,
    pub(crate) query: QueryRules,
    pub(crate) per_page: PerPage,
    /// False after `.without_total()`.
    pub(crate) count: bool,
    pub(crate) before_query: Slot<ListQuery<S>>,
    pub(crate) after_query: Slot<PageResult<S>>,
}

/// Starts a paginate endpoint with its page size rules (`Resource::paginate`).
pub(crate) fn paginate<S: Send + Sync + 'static>(per_page: PerPage) -> Paginate<S> {
    Paginate {
        common: EndpointCommon::default(),
        query: QueryRules::default(),
        per_page,
        count: true,
        before_query: Slot::new("before_query"),
        after_query: Slot::new("after_query"),
    }
}

impl<S: Send + Sync + 'static> Paginate<S> {
    /// `?sort=name,-created_at` may use these columns (appends).
    pub fn sortable(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        self.query.add_sort_by(columns);
        self
    }

    /// The order when the client sends no `sort`: `.default_sort([desc(CREATED_AT)])` (replaces).
    /// The primary key is always added last, so pages are stable.
    pub fn default_sort(&mut self, order: impl IntoIterator<Item = (Column, Order)>) -> &mut Self {
        self.query.default_sort = order.into_iter().collect();
        self
    }

    /// The output shape of the returned rows (replaces; overrides `Resource::view`). Hooks still
    /// see the raw row.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// The page size when the client sends no `per_page` (replaces the default of the
    /// `PerPage` given to `paginate(..)`).
    pub fn per_page(&mut self, default: u64) -> &mut Self {
        self.per_page.default = default;
        self
    }

    /// The largest `per_page` the client may ask for (replaces the max of the `PerPage` given
    /// to `paginate(..)`).
    pub fn max_per_page(&mut self, max: u64) -> &mut Self {
        self.per_page.max = max;
        self
    }

    /// No `COUNT(*)`: the answer has no `total` and no `lastPage`, `hasNext` still says whether
    /// another page exists (Kervan reads one row more than the page). Pages still use OFFSET, so
    /// deep pages stay slow and inserted rows still shift pages; for infinite scroll use
    /// `cursor_paginate`.
    pub fn without_total(&mut self) -> &mut Self {
        self.count = false;
        self
    }

    /// Awaited before the query runs; can narrow `ctx.query`.
    pub fn before_query(&mut self, hook: impl Hook<ListQuery<S>>) -> &mut Self {
        self.before_query.push_hook(hook);
        self
    }

    pub fn before_query_event(&mut self, event: impl Event<ListQuery<S>>) -> &mut Self {
        self.before_query.push_event(event);
        self
    }

    /// Awaited after the page is loaded; can change `ctx.result`.
    pub fn after_query(&mut self, hook: impl Hook<PageResult<S>>) -> &mut Self {
        self.after_query.push_hook(hook);
        self
    }

    pub fn after_query_event(&mut self, event: impl Event<PageResult<S>>) -> &mut Self {
        self.after_query.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for Paginate<S> {
    type State = S;
    type Final = PageResult<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, PageResult<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> super::ReadEndpoint for Paginate<S> {
    fn query_rules_mut(&mut self) -> &mut QueryRules {
        &mut self.query
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for Paginate<S> {}
