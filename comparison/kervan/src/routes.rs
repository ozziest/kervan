//! Custom routes that belong to no table.
//!
//! `GET /api/health`: a custom route. The handler is plain code behind Kervan's wrapper (middlewares,
//! panic catching); nothing of a built-in endpoint runs unless it is called here.

use kervan::prelude::*;

use crate::app::{Api, RequestCtx};
use crate::schema::users;

// docs:start health
/// The route and its documentation (Kervan cannot see what a handler sends).
pub fn health(api: &mut Api) {
    api.route(route::get("/health")).handler(check).doc(
        RouteDocument::new("Health check")
            .description("Answers when the server and its database work.")
            .response(
                200,
                "Up.",
                Shape::json(json!({
                    "type": "object",
                    "properties": { "status": { "const": "ok" } },
                    "required": ["status"],
                })),
            ),
    );
}

/// `200 {"status":"ok"}` when the database answers.
pub async fn check(ctx: RequestCtx) -> Result<Response, Halt> {
    ctx.db.count(&SelectQuery::new(&users::TABLE)).await?;
    Ok(Response::ok(json!({ "status": "ok" })))
}
// docs:end health
