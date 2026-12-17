use super::{Endpoint, EndpointCommon};
use crate::context::{ListQuery, PageResult};
use crate::hooks::{Event, Hook, Slot};
use crate::query::{PerPage, QueryRules};
use crate::schema::Column;
use crate::search::SearchIndex;
use crate::view::View;

/// `GET /{path}/search?text=..` → `200` + `{ data, pagination }`, rows in relevance order (or in
/// `?sort=` order, relevance breaking ties).
/// Flow: `kervan::handlers::search`.
///
/// The engine finds ids; the rows are read from the database with every condition of the
/// endpoint (parent, soft delete, `where_eq`, `before_query` hooks). `fields`, `with` and `q`
/// (on the index's keys) and `sort` (on sortable keys) can be opened as on `paginate`; `trashed`
/// does not exist here (`KERVAN-E051`).
pub struct Search<S> {
    pub(crate) common: EndpointCommon<S, PageResult<S>>,
    pub(crate) index: SearchIndex,
    pub(crate) query: QueryRules,
    pub(crate) per_page: PerPage,
    pub(crate) before_query: Slot<ListQuery<S>>,
    pub(crate) after_query: Slot<PageResult<S>>,
    pub(crate) highlight: Vec<Column>,
}

/// Starts a search endpoint (`Resource::search`).
pub(crate) fn search<S: Send + Sync + 'static>(index: SearchIndex, per_page: PerPage) -> Search<S> {
    Search {
        common: EndpointCommon::default(),
        index,
        query: QueryRules::default(),
        per_page,
        before_query: Slot::new("before_query"),
        after_query: Slot::new("after_query"),
        highlight: Vec::new(),
    }
}

impl<S: Send + Sync + 'static> Search<S> {
    /// `?sort=-created_at` may use these columns (appends). The engine sorts, so each must be one
    /// of the index's `keys` with an order the engine keeps: a number, a timestamp or a boolean
    /// (`KERVAN-E051`). Equal values keep relevance order, then the primary key.
    pub fn sortable(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        self.query.add_sort_by(columns);
        self
    }

    /// The order when the client sends no `sort` (replaces). Without it: relevance, best first.
    pub fn default_sort(&mut self, order: impl IntoIterator<Item = (Column, crate::query::Order)>) -> &mut Self {
        self.query.default_sort = order.into_iter().collect();
        self
    }

    /// The output shape of the returned rows (replaces; overrides `Resource::view`).
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// Adds `_highlight` to each returned row: for each of these fields (of the index,
    /// `KERVAN-E052`) whose value in the response has a matching word, fragments of the value as
    /// plain parts, `{"title": [[{"text": "Learn "}, {"text": "Rust", "match": true}]]}`. No HTML:
    /// the client marks the parts. The value marked is the one in the response (after the view
    /// and `?fields=`); a field the response leaves out is not highlighted (replaces).
    pub fn highlight(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        self.highlight = columns.into_iter().collect();
        self
    }

    /// Awaited before the engine is asked; can narrow `ctx.query` (the database query the
    /// engine's ids are checked with). `ctx.page` may change too.
    pub fn before_query(&mut self, hook: impl Hook<ListQuery<S>>) -> &mut Self {
        self.before_query.push_hook(hook);
        self
    }

    pub fn before_query_event(&mut self, event: impl Event<ListQuery<S>>) -> &mut Self {
        self.before_query.push_event(event);
        self
    }

    /// Awaited after the rows are loaded; can change `ctx.result`.
    pub fn after_query(&mut self, hook: impl Hook<PageResult<S>>) -> &mut Self {
        self.after_query.push_hook(hook);
        self
    }

    pub fn after_query_event(&mut self, event: impl Event<PageResult<S>>) -> &mut Self {
        self.after_query.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for Search<S> {
    type State = S;
    type Final = PageResult<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, PageResult<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> super::ReadEndpoint for Search<S> {
    fn query_rules_mut(&mut self) -> &mut QueryRules {
        &mut self.query
    }
}

impl<S: Send + Sync + 'static> super::ScopedEndpoint for Search<S> {}
