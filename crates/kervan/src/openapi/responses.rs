//! Response objects. Every JSON response carries `Content-Language` (`app::wrapper`).

use serde_json::{Value, json};

use super::registry::Components;
use super::schema;

pub(crate) fn json_body(description: &str, schema: Value) -> Value {
    json!({
        "description": description,
        "headers": {
            "Content-Language": { "description": "The language of the messages in the body.", "schema": { "type": "string" } }
        },
        "content": { "application/json": { "schema": schema } },
    })
}

/// The error shapes, registered once.
pub(crate) struct Errors {
    error: Value,
    validation: Value,
}

impl Errors {
    pub(crate) fn new(components: &mut Components) -> Self {
        Self {
            error: components.add("Error", schema::error()),
            validation: components.add("ValidationErrors", schema::validation_errors()),
        }
    }

    /// `$ref` of the error body (`code`, `message`, `params`).
    pub(crate) fn error_ref(&self) -> Value {
        self.error.clone()
    }

    /// `$ref` of the validation error body.
    pub(crate) fn validation_ref(&self) -> Value {
        self.validation.clone()
    }

    /// The error body with this description.
    pub(crate) fn error(&self, description: &str) -> Value {
        json_body(description, self.error.clone())
    }

    /// A 400 of a write: a bad request, or validation errors.
    pub(crate) fn invalid(&self) -> Value {
        json_body(
            "A bad request (`error`), or validation errors: every failing field with its messages (`errors`).",
            json!({ "oneOf": [self.error.clone(), self.validation.clone()] }),
        )
    }
}
