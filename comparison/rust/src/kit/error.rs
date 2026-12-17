//! Errors a handler returns; each one is a JSON response.

use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

#[derive(Debug)]
pub enum ApiError {
    /// `{"error": ".."}` with a status (and maybe headers).
    Status(StatusCode, String, Vec<(HeaderName, HeaderValue)>),
    /// `400 {"errors": {"field": [".."]}}`.
    Validation(Map<String, Value>),
    /// A body that is not JSON: answered before the route, so without Content-Language.
    BadJson,
    /// Anything else: logged, and the client sees only `500`.
    Internal(String),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self::Status(status, message.into(), Vec::new())
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn not_found(table: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, format!("The item is not found on {table}."))
    }

    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "Unauthorized")
    }

    pub fn field(field: &str, message: String) -> Self {
        let mut errors = Map::new();
        errors.insert(field.to_string(), json!([message]));
        Self::Validation(errors)
    }
}

/// Marks a response that must not get a Content-Language header.
#[derive(Clone, Copy)]
pub struct NoLanguage;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            ApiError::Status(status, message, headers) => {
                let mut response = (status, axum::Json(json!({ "error": message }))).into_response();
                response.headers_mut().extend(headers);
                response
            }
            ApiError::Validation(errors) => {
                (StatusCode::BAD_REQUEST, axum::Json(json!({ "errors": errors }))).into_response()
            }
            ApiError::BadJson => {
                let mut response = ApiError::bad_request("The request body is not valid JSON.").into_response();
                response.extensions_mut().insert(NoLanguage);
                response
            }
            ApiError::Internal(cause) => {
                tracing::error!(%cause, "request failed");
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error").into_response()
            }
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        ApiError::Internal(format!("database: {e}"))
    }
}
