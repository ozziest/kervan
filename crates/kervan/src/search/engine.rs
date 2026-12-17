use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use super::{SearchDoc, SearchIndex};
use crate::query::Op;
use crate::schema::Column;

/// The future every `SearchEngine` method returns.
pub type SearchFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, SearchError>> + Send + 'a>>;

/// The common interface of search engines. Kervan ships `OpenSearch` (feature `opensearch`) and
/// `MemoryEngine` (in-process, for tests); another engine implements this trait and is passed
/// to `Api::search_engine`.
///
/// The engine only stores documents and returns ids. Rows are always read from the database
/// with every condition of the endpoint, so the engine never decides who sees what.
pub trait SearchEngine: Send + Sync + 'static {
    /// Answers when the engine is reachable (readiness checks). The default says yes.
    fn ping(&self) -> SearchFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    /// Creates the index if it does not exist; an existing one is left as it is.
    fn ensure_index<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, ()>;

    /// Adds or replaces documents (by id).
    fn upsert<'a>(&'a self, index: &'a SearchIndex, docs: &'a [SearchDoc]) -> SearchFuture<'a, ()>;

    /// Removes documents by id. An id that is not there is not an error.
    fn remove<'a>(&'a self, index: &'a SearchIndex, ids: &'a [Value]) -> SearchFuture<'a, ()>;

    /// The ids matching `query`, best first, and how many match in all.
    fn search<'a>(&'a self, index: &'a SearchIndex, query: &'a SearchQuery) -> SearchFuture<'a, SearchHits>;

    /// Reindex, step 1: creates an empty copy of the index and returns its name. Searches keep
    /// using the current one.
    fn begin_rebuild<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, String>;

    /// Reindex, step 2: writes documents into the copy from `begin_rebuild`.
    fn rebuild_upsert<'a>(
        &'a self,
        index: &'a SearchIndex,
        target: &'a str,
        docs: &'a [SearchDoc],
    ) -> SearchFuture<'a, ()>;

    /// Reindex, step 3: the copy becomes the index in one step; the old one is dropped.
    fn finish_rebuild<'a>(&'a self, index: &'a SearchIndex, target: &'a str) -> SearchFuture<'a, ()>;

    /// Differences between the definition and the engine's index (empty: they match).
    fn check<'a>(&'a self, index: &'a SearchIndex) -> SearchFuture<'a, Vec<String>>;
}

/// What the search endpoint asks the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchQuery {
    /// The client's text, as plain words: never parsed as a query language.
    pub text: String,
    /// Exact conditions on the index's `keys` (parent link, `where_eq`), so paging and `total`
    /// are right. Not a permission check: the database check comes after.
    pub equals: Vec<(Column, Value)>,
    /// The client's `?q=` filter, on the index's `keys` only (`KERVAN-E051`). Like `equals`, it
    /// keeps paging and `total` right; the database applies it again.
    pub filter: Option<SearchFilter>,
    /// `?sort=` (or the endpoint's `default_sort`): sort by these, then by relevance, then by
    /// the primary key ascending. Empty: relevance, then the primary key. **Every engine must
    /// apply it**, with missing and `null` values last in both directions (as the database
    /// does). Only keys `sortable_on_engine` accepts reach an engine (`KERVAN-E051`).
    pub sort: Vec<(Column, crate::query::Order)>,
    pub from: u64,
    pub size: u64,
}

/// Column types whose order in the engine is the database's order: numbers, booleans,
/// timestamps (stored as fixed-width UTC text, so text order is time order), dates and times
/// (fixed-width text too). Not decimal
/// (stored as text: "10" < "9") nor text keys (byte order, not the database's collation).
pub(crate) fn sortable_on_engine(column: Column) -> bool {
    use crate::schema::ColumnType;
    matches!(
        column.ty,
        ColumnType::Integer
            | ColumnType::BigInt
            | ColumnType::Real
            | ColumnType::Boolean
            | ColumnType::Timestamp
            | ColumnType::Date
            | ColumnType::Time
    )
}

/// A `?q=` filter as the engine sees it: SQL meaning, values as stored in the documents.
///
/// A condition on a missing or `null` value is false, as in SQL: `user_id <> 7` does not match
/// a document without `user_id`. Only `Null` matches it.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchFilter {
    /// Every item matches.
    All(Vec<SearchFilter>),
    /// At least one item matches.
    Any(Vec<SearchFilter>),
    /// `column op values`. `values`: none for `Null`/`NotNull`, two for `Between`/`NotBetween`,
    /// the list for `In`/`NotIn`, else one. The LIKE operators never reach an engine.
    Cond { column: Column, op: Op, values: Vec<Value> },
}

/// The engine's answer: ids in relevance order, and the number of all matches.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchHits {
    pub ids: Vec<Value>,
    pub total: u64,
}

/// Why an engine call failed.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchError {
    /// The engine cannot be reached or answered with a server error. Worth retrying; the search
    /// endpoint answers 503.
    Unavailable(String),
    /// The engine refused the request (bad mapping, missing index...). Retrying does not help.
    Rejected(String),
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SearchError::Unavailable(m) => write!(f, "search engine unavailable: {m}"),
            SearchError::Rejected(m) => write!(f, "search engine refused the request: {m}"),
        }
    }
}

impl std::error::Error for SearchError {}
