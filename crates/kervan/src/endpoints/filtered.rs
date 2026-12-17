use super::Endpoint;
use crate::query::{Filters, Op, QueryRules};
use crate::schema::{Column, Relation};

/// What the client may send in `?q=` to `delete_where` and `patch_where`, and whether it must
/// send something.
#[derive(Default)]
pub struct WhereRules {
    pub(crate) query: QueryRules,
    pub(crate) require_filter: bool,
}

/// Methods of `delete_where` and `patch_where`: which rows a request may pick. The rows are the
/// ones `?q=` matches, inside the endpoint's `where_eq`, the row scope and the parent. On
/// `bulk_delete` and `bulk_patch`, which take ids, these are a build error (`KERVAN-E115`).
pub trait FilteredEndpoint: Endpoint {
    #[doc(hidden)]
    fn where_rules_mut(&mut self) -> &mut WhereRules;

    /// Opens `?q=` on one column with these operators (appends; one line per column).
    fn filter(&mut self, column: Column, ops: impl AsRef<[Op]>) -> &mut Self {
        self.where_rules_mut()
            .query
            .filters
            .get_or_insert_with(Filters::new)
            .column(column, ops);
        self
    }

    /// Opens `?q={"<relation>.<column>": ..}` on a column of a related table (appends).
    fn filter_related(&mut self, relation: Relation, column: Column, ops: impl AsRef<[Op]>) -> &mut Self {
        self.where_rules_mut()
            .query
            .filters
            .get_or_insert_with(Filters::new)
            .related(relation, column, ops);
        self
    }

    /// A request without `?q=` is `400 filter.required`. An endpoint needs this or a `where_eq`
    /// (`KERVAN-E116`), so no request can reach every row.
    fn require_filter(&mut self) -> &mut Self {
        self.where_rules_mut().require_filter = true;
        self
    }
}
