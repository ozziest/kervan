use super::Endpoint;

/// How many items one request of a bulk endpoint may carry: `.max_items(n)` or
/// `.unlimited("why")`. One of the two is required (`KERVAN-E107`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BulkLimit {
    pub(crate) max_items: Option<usize>,
    pub(crate) unlimited: Option<&'static str>,
}

impl BulkLimit {
    /// The most items a request may carry; `None` with `.unlimited(..)`.
    pub(crate) fn max(&self) -> Option<usize> {
        match self.unlimited {
            Some(_) => None,
            None => self.max_items,
        }
    }
}

/// Methods the three bulk endpoints (`bulk_insert`, `bulk_patch`, `bulk_delete`) share.
///
/// ```no_run
/// use kervan::prelude::*;
/// # use kervan::schema::{Column, ColumnType, Table};
/// # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
/// # const TABLE: Table = Table::new("users", ID, &[ID]);
/// fn bulk(endpoint: &mut impl BulkEndpoint) {
///     endpoint.max_items(100);
/// }
/// let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
/// let users = api.resource("users", &TABLE);
/// users.bulk_insert().with(bulk);
/// users.bulk_delete().with(bulk);
/// ```
///
/// A single-row endpoint is not a bulk endpoint:
///
/// ```compile_fail,E0599
/// use kervan::prelude::*;
/// # use kervan::schema::{Column, ColumnType, Table};
/// # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
/// # const TABLE: Table = Table::new("users", ID, &[ID]);
/// let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
/// api.resource("users", &TABLE).insert().max_items(100);
/// ```
pub trait BulkEndpoint: Endpoint {
    #[doc(hidden)]
    fn limit_mut(&mut self) -> &mut BulkLimit;

    /// The most items one request may carry (1 to 10 000). More is a `400 bulk.too_many`, before
    /// anything is read or written.
    fn max_items(&mut self, max: usize) -> &mut Self {
        self.limit_mut().max_items = Some(max);
        self
    }

    /// No limit on the number of items, and why that is safe. The reason stays in the code for
    /// review. Prefer `.max_items(n)`: one request holds its transaction until every item is written.
    fn unlimited(&mut self, why: &'static str) -> &mut Self {
        self.limit_mut().unlimited = Some(why);
        self
    }
}
