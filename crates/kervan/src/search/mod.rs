//! Full-text search through an external engine, kept in step with the database.
//!
//! ```ignore
//! // src/search.rs
//! pub const POSTS_INDEX: SearchIndex = SearchIndex::new("posts", &posts::TABLE)
//!     .fields(&[posts::TITLE, posts::BODY])  // searched
//!     .keys(&[posts::USER_ID])              // kept for filters
//!     .soft_delete(posts::DELETED_AT);
//!
//! // main.rs
//! api.search_engine(OpenSearch::connect("https://localhost:9200")?.index_prefix("blog"));
//!
//! // tables/posts.rs
//! posts.insert().sync_search(&POSTS_INDEX);
//! posts.update().sync_search(&POSTS_INDEX);
//! posts.delete().sync_search(&POSTS_INDEX);
//! posts.search(&POSTS_INDEX, PerPage { default: 10, min: 1, max: 50 });  // GET /posts/search?text=..
//! ```
//!
//! - **Explicit sync.** Every endpoint that writes to an indexed table says
//!   `.sync_search(&INDEX)` or `.skip_search_sync("<why>")` (`KERVAN-E046`).
//! - **After the commit.** Changes are sent by a background worker that reads the row at that
//!   moment (see [`sync`](self::SearchRuntime)); a rolled-back request sends nothing. The index
//!   is eventually consistent: a search right after a write may not see it yet.
//! - **The database decides.** The engine returns ids; rows are read from the database with
//!   every condition of the endpoint (parent, soft delete, `where_eq`, hooks). An id the database
//!   does not confirm is dropped, so a stale index can hide a row but never show a wrong one.

mod engine;
mod filter;
pub(crate) mod highlight;
mod index;
pub(crate) mod manage;
mod memory;
#[cfg(feature = "opensearch")]
mod opensearch;
mod sync;
mod text;

pub(crate) use engine::sortable_on_engine;
pub use engine::{SearchEngine, SearchError, SearchFilter, SearchFuture, SearchHits, SearchQuery};
pub(crate) use filter::{engine_ops, json as engine_value, to_engine};
pub use index::{SearchDoc, SearchIndex};
pub use memory::MemoryEngine;
#[cfg(feature = "opensearch")]
pub use opensearch::OpenSearch;
pub(crate) use sync::SearchOp;
pub use sync::SearchRuntime;

/// The key of the highlight object on each row of a search endpoint with `.highlight(..)`.
pub const HIGHLIGHT_KEY: &str = "_highlight";
/// The longest search text, in characters (longer is a 400).
pub const MAX_TEXT: usize = 200;
/// The deepest result an engine pages to (`page * per_page`); deeper is a 400.
pub const MAX_RESULT_WINDOW: u64 = 10_000;
