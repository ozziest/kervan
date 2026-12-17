//! OpenAPI 3.1 from the builders. No reflection: every endpoint already
//! knows its table, fillable columns, rules, query features, view and includes. Generated once,
//! at build.
//!
//! `Api::openapi("/openapi.json")` serves it; nothing is served unless asked.
//!
//! - `schema`, `input`: column types → JSON Schema of what is written and what is accepted;
//!   rules narrow what is accepted.
//! - `row`, `body`, `filter`, `params`, `responses`: the shapes of one operation.
//! - `reads`, `writes`, `operation`: one route → one operation.
//! - `registry`: named shapes in `components/schemas`; `document` puts it all together.

mod body;
mod bulk;
mod custom;
mod document;
mod filter;
mod input;
mod middleware;
mod nested;
mod operation;
mod params;
mod reads;
mod registry;
mod responses;
mod row;
mod schema;
mod shape;
mod version;
mod writes;

pub(crate) use document::document;
pub(crate) use middleware::schemes;
