//! What Kervan cannot see in your code, written next to it for the OpenAPI document:
//!
//! - `DocumentedMiddleware`: a middleware and what it means for a client (security scheme,
//!   extra responses such as 401 or 429). Wherever it is attached, its documentation goes too.
//! - `RouteDocument`: summary, parameters, body and responses of a custom route.
//! - `Shape`: a JSON shape in those documents, or one Kervan already generates (a view's row, the
//!   error body).
//! - `SecurityScheme`: how a client authenticates.
//!
//! `View::document_field(..)` documents a field a view map adds.

pub(crate) mod middleware;
mod route;
mod security;
mod shape;

pub use middleware::{DocumentedMiddleware, MiddlewareDocumentation};
pub use route::RouteDocument;
pub use security::SecurityScheme;
pub use shape::Shape;
pub(crate) use shape::ShapeKind;
