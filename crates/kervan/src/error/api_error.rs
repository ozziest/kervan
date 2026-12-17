use axum::http::StatusCode;
use serde_json::{Map, Value, json};

use crate::i18n::{Message, Render};

/// Each field's failed rules, in rule order.
pub type FieldErrors = Vec<(String, Vec<Message>)>;

/// A client-facing error. The body is
/// `{ "code": "item.not_found", "message": "..", "params": { .. } }`, and for validation also
/// `"errors": { "<field>": [{ "code", "params", "message" }, ..] }`.
///
/// `code` is the contract: clients decide by it, never by `message`. `params` hold limits and
/// names the developer wrote, never a value the client sent.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    /// English. Translated by `Api::translate` when the response is written.
    pub message: String,
    pub params: Map<String, Value>,
    /// Validation only: each field's failed rules, in rule order.
    pub errors: Vec<(String, Vec<Message>)>,
    /// Validation of a bulk endpoint: each failed item (its index, or its id on `bulk_patch`)
    /// with its fields' failed rules. Sent as `"items": { "3": { "email": [..] } }`.
    pub items: Vec<(String, FieldErrors)>,
    /// Extra response headers (`Retry-After` ..).
    pub headers: Vec<(String, String)>,
    /// Logged, never sent to the client (only set by [`ApiError::internal`]).
    pub detail: Option<String>,
}

impl ApiError {
    /// `ApiError::new(StatusCode::CONFLICT, "order.paid", "The order is already paid.")`.
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            params: Map::new(),
            errors: Vec::new(),
            items: Vec::new(),
            headers: Vec::new(),
            detail: None,
        }
    }

    /// 400
    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }

    /// 401
    pub fn unauthorized(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, code, message)
    }

    /// 403
    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    /// 404
    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code, message)
    }

    /// Adds a param (a limit or a name the developer wrote; never a value the client sent).
    pub fn param(mut self, name: &'static str, value: impl Into<Value>) -> Self {
        self.params.insert(name.to_string(), value.into());
        self
    }

    /// Adds a response header.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// `400`, code `validation`, with each field's messages.
    pub fn validation(errors: Vec<(String, Vec<Message>)>) -> Self {
        Self { errors, ..Self::bad_request("validation", "The request has invalid fields.") }
    }

    /// `400`, code `validation`, with each failed item's fields (bulk endpoints).
    pub fn bulk_validation(items: Vec<(String, FieldErrors)>) -> Self {
        Self { items, ..Self::bad_request("validation", "The request has invalid items.") }
    }

    /// 500, code `internal`. The client sees `Internal server error`; `err` is only logged.
    pub fn internal(err: impl std::fmt::Display) -> Self {
        Self {
            detail: Some(err.to_string()),
            ..Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Internal server error")
        }
    }

    /// The message in the request language: the hook's text, else English.
    pub fn render(&self, render: Render<'_>) -> String {
        render
            .hook(self.code, &self.params)
            .unwrap_or_else(|| self.message.clone())
    }

    /// The response body.
    pub fn to_json(&self, render: Render<'_>) -> Value {
        let mut body = json!({ "code": self.code, "message": self.render(render), "params": self.params });
        if !self.errors.is_empty() {
            body["errors"] = fields_json(&self.errors, render);
        }
        if !self.items.is_empty() {
            let items: Map<String, Value> = self
                .items
                .iter()
                .map(|(item, fields)| (item.clone(), fields_json(fields, render)))
                .collect();
            body["items"] = Value::Object(items);
        }
        body
    }

    /// The messages of `field`, for tests and logs.
    pub fn field(&self, field: &str) -> &[Message] {
        self.errors
            .iter()
            .find(|(f, _)| f == field)
            .map(|(_, m)| m.as_slice())
            .unwrap_or(&[])
    }
}

/// `{ "<field>": [{ "code", "params", "message" }, ..] }`
fn fields_json(fields: &[(String, Vec<Message>)], render: Render<'_>) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(field, messages)| {
                (field.clone(), Value::Array(messages.iter().map(|m| m.to_json(render)).collect()))
            })
            .collect(),
    )
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.status, self.code, self.message)?;
        for (field, messages) in &self.errors {
            let codes: Vec<&str> = messages.iter().map(Message::code).collect();
            write!(f, " [{field}: {}]", codes.join(", "))?;
        }
        for (item, fields) in &self.items {
            for (field, messages) in fields {
                let codes: Vec<&str> = messages.iter().map(Message::code).collect();
                write!(f, " [{item}.{field}: {}]", codes.join(", "))?;
            }
        }
        Ok(())
    }
}
