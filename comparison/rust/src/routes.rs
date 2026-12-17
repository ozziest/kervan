//! Routes that belong to no table.

use std::sync::Arc;

use axum::Json;
use serde_json::{Value, json};

use crate::app::{AppState, State};
use crate::kit::db::select_all;
use crate::kit::error::ApiResult;
use crate::kit::openapi::{Api, RouteDoc};
use crate::schema::USERS;

/// GET /health: 200 {"status":"ok"} when the database answers.
pub fn health(api: &mut Api<Arc<AppState>>) {
    let up = json!({ "type": "object", "properties": { "status": { "const": "ok" } }, "required": ["status"] });
    api.add(
        "get",
        "/health",
        check,
        RouteDoc { summary: "Health check", tag: "health", ok: (200, Some(up)), custom: true, ..Default::default() },
    );
}

async fn check(state: State) -> ApiResult<Json<Value>> {
    state.db.conn().count(&select_all(&USERS)).await?;
    Ok(Json(json!({ "status": "ok" })))
}
