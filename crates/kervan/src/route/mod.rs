//! Custom routes: your own handler behind the same wrapper (middlewares, transaction, panic
//! catching, commit/rollback).
//!
//! ```ignore
//! use kervan::route;
//!
//! api.route(route::get("/health")).handler(health);    // /api/health
//! users.route(route::get("/stats")).handler(stats);  // /api/users/stats
//!
//! pub async fn stats(ctx: RequestCtx) -> Result<Response, Halt> {
//!     let total = ctx.db.count(&SelectQuery::new(&users::TABLE)).await?;
//!     Ok(Response::ok(json!({ "total": total })))
//! }
//! ```
//!
//! The handler is entirely your code: nothing of a built-in endpoint (parent check, soft delete
//! filter, view, validation) runs unless you call it.

mod builder;
mod handler;
mod static_json;
mod static_page;

pub use builder::CustomRoute;
pub use handler::RouteHandler;
pub(crate) use static_json::StaticJson;
pub(crate) use static_page::StaticPage;

use axum::http::Method;

/// `GET path`
pub fn get<S: Send + Sync + 'static>(path: &'static str) -> CustomRoute<S> {
    CustomRoute::new(Method::GET, path)
}

/// `POST path`
pub fn post<S: Send + Sync + 'static>(path: &'static str) -> CustomRoute<S> {
    CustomRoute::new(Method::POST, path)
}

/// `PUT path`
pub fn put<S: Send + Sync + 'static>(path: &'static str) -> CustomRoute<S> {
    CustomRoute::new(Method::PUT, path)
}

/// `PATCH path`
pub fn patch<S: Send + Sync + 'static>(path: &'static str) -> CustomRoute<S> {
    CustomRoute::new(Method::PATCH, path)
}

/// `DELETE path`
pub fn delete<S: Send + Sync + 'static>(path: &'static str) -> CustomRoute<S> {
    CustomRoute::new(Method::DELETE, path)
}
