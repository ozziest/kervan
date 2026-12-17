//! Who may call an endpoint. Handlers call these first.

use axum::http::header;

use crate::app::AppState;
use crate::kit::error::{ApiError, ApiResult};
use crate::kit::request::Req;

/// The request's bearer token is the admin token. An empty admin token never matches.
pub fn is_admin(req: &Req, state: &AppState) -> bool {
    let token = req
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .trim();
    !state.admin_token.is_empty() && constant_time_eq(token.as_bytes(), state.admin_token.as_bytes())
}

/// `Authorization: Bearer <ADMIN_TOKEN>` or 401.
pub fn require_admin(req: &Req, state: &AppState) -> ApiResult<()> {
    if is_admin(req, state) { Ok(()) } else { Err(ApiError::unauthorized()) }
}

/// Compares without stopping at the first different byte, so the response time does not tell
/// an attacker how much of a guessed token was right.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}
