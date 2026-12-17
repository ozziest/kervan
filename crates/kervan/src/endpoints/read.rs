use super::Endpoint;
use crate::include::Include;
use crate::query::{FieldsRule, Filters, Op, QueryRules};
use crate::schema::{Column, Relation};
use crate::view::View;

/// Methods the three read endpoints (`paginate`, `list_all`, `show`) share: what the client may
/// ask for in the query string. Nothing is open unless a line here opens it.
///
/// ```ignore
/// posts.paginate(PAGINATE_DEFAULTS)
///     .fields([ID, TITLE])                 // ?fields=id,title
///     .filter(TITLE, Ops::TEXT)            // ?q={"title.$like":"%rust%"}
///     .include(AUTHOR, public_user());     // ?with=author
/// ```
pub trait ReadEndpoint: Endpoint {
    #[doc(hidden)]
    fn query_rules_mut(&mut self) -> &mut QueryRules;

    /// Opens `?with=<relation name>` with the related rows in `view` (appends). The view is
    /// required, so the shape of related rows (hidden columns!) is always visible in review;
    /// `View::raw(&TABLE)` says "as stored" explicitly. For nested includes, picked fields or an
    /// order, use `include_spec`.
    fn include(&mut self, relation: Relation, view: View) -> &mut Self {
        self.query_rules_mut()
            .includes
            .push(Include::new(relation, view));
        self
    }

    /// Opens `?with=` with a full `Include` (nested includes, `fields`, `order_by`) (appends).
    fn include_spec(&mut self, include: Include) -> &mut Self {
        self.query_rules_mut().includes.push(include);
        self
    }

    /// Adds `"_can": {"update": true, "delete": false}` to every row of the response: the answer
    /// of the table's policy (`Api::policy`) for these actions on that row, so a client knows
    /// which buttons to show. Only the action rules run (column rules need a form). Each row
    /// runs the rules once per action: keep it to the pages that show the buttons. Needs a
    /// policy on the table (`KERVAN-E114`).
    fn can(&mut self, actions: impl IntoIterator<Item = crate::policy::Action>) -> &mut Self {
        self.common_mut().can = actions.into_iter().collect();
        self
    }

    /// `?fields=id,name` may pick from these columns (appends). The response then has only the
    /// picked columns; hooks and view maps still see whole rows.
    fn fields(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        self.query_rules_mut().add_fields(columns);
        self
    }

    /// `?fields=` may pick any column of the table.
    fn fields_any(&mut self) -> &mut Self {
        self.query_rules_mut().fields = FieldsRule::Any;
        self
    }

    /// Opens `?q=` on one column with these operators (appends; one line per column).
    fn filter(&mut self, column: Column, ops: impl AsRef<[Op]>) -> &mut Self {
        self.query_rules_mut()
            .filters
            .get_or_insert_with(Filters::new)
            .column(column, ops);
        self
    }

    /// Opens `?q={"<relation>.<column>": ..}` on a column of a `has_one` related table (appends).
    /// Kervan adds one `LEFT JOIN` per relation used.
    fn filter_related(&mut self, relation: Relation, column: Column, ops: impl AsRef<[Op]>) -> &mut Self {
        self.query_rules_mut()
            .filters
            .get_or_insert_with(Filters::new)
            .related(relation, column, ops);
        self
    }

    /// Caches this endpoint's `200` responses (replaces). Needs `Api::cache_store` (`KERVAN-E040`).
    /// A hit skips the handler: no query, no hooks, no `after_commit_event`.
    fn cache(&mut self, cache: crate::cache::Cache) -> &mut Self {
        self.common_mut().cache = Some(cache);
        self
    }

    /// Opens `?trashed=true`: soft-deleted rows are included. Needs `Resource::soft_delete`
    /// (`KERVAN-E013`).
    fn with_trashed(&mut self) -> &mut Self {
        self.query_rules_mut().with_trashed = true;
        self
    }
}
