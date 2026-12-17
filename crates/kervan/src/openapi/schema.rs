//! Column types → JSON Schema of what the server writes (OpenAPI 3.1 uses JSON Schema
//! 2020-12), and the shared error and pagination shapes. What the server reads is in `input`.

use serde_json::{Value, json};

use crate::schema::{Column, ColumnType};

/// A time of day as the server writes it: always microseconds.
pub(crate) const TIME_OUTPUT: &str = r"^([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\.[0-9]{6}$";
/// A time of day as the server reads it (`value::parse_time`).
pub(crate) const TIME_INPUT: &str = r"^([01][0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9](\.[0-9]{1,6})?)?$";

/// A column value in a response, as `db::decode` writes it.
pub(crate) fn output(column: &Column) -> Value {
    let mut schema = match column.ty {
        ColumnType::Integer => json!({ "type": "integer", "format": "int32" }),
        ColumnType::BigInt => json!({ "type": "integer", "format": "int64" }),
        ColumnType::Real => json!({ "type": "number" }),
        ColumnType::Boolean => json!({ "type": "boolean" }),
        ColumnType::Text => json!({ "type": "string" }),
        ColumnType::Varchar(n) => json!({ "type": "string", "maxLength": n }),
        // `format_timestamp`: RFC 3339, UTC, microseconds.
        ColumnType::Timestamp => json!({ "type": "string", "format": "date-time" }),
        // `format_date`.
        ColumnType::Date => json!({ "type": "string", "format": "date" }),
        // `format_time`. Not `format: time`: JSON Schema's time has a time zone offset.
        ColumnType::Time => json!({ "type": "string", "pattern": TIME_OUTPUT }),
        ColumnType::Uuid => json!({ "type": "string", "format": "uuid" }),
        // A string, so no precision is lost.
        ColumnType::Numeric => json!({ "type": "string", "format": "decimal" }),
        ColumnType::Json => json!({}),
        // The bytes as a JSON array of numbers.
        ColumnType::Blob => json!({ "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 } }),
        ColumnType::Enum(e) => json!({ "type": "string", "enum": e.values }),
    };
    if column.nullable
        && let Some(ty) = schema.get("type").cloned()
    {
        schema["type"] = json!([ty, "null"]);
        if let Some(Value::Array(values)) = schema.get_mut("enum") {
            values.push(Value::Null);
        }
    }
    schema
}

/// `code`, `message`, `params`: what every error body has.
fn error_properties() -> Value {
    json!({
        "code": {
            "type": "string",
            "description": "Stable and machine-readable (`item.not_found`, `validation` ..). Decide by this, never by `message`.",
        },
        "message": { "type": "string", "description": "For people, in the response's `Content-Language`." },
        "params": {
            "type": "object",
            "description": "Limits and names that complete the message (`{ \"max\": 50 }`). Never a value the client sent.",
        },
    })
}

/// `{ "code", "message", "params" }`: every error but validation (so a 400 matches exactly one
/// of the two).
pub(crate) fn error() -> Value {
    let mut properties = error_properties();
    properties["code"]["not"] = json!({ "const": "validation" });
    json!({
        "type": "object",
        "properties": properties,
        "required": ["code", "message", "params"],
    })
}

/// The error body plus `errors`: each failing field's messages, every field at once.
pub(crate) fn validation_errors() -> Value {
    let mut properties = error_properties();
    properties["code"]["const"] = json!("validation");
    properties["errors"] = json!({
        "type": "object",
        "additionalProperties": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "The rule (`required`, `min.chars` ..)." },
                    "params": { "type": "object" },
                    "message": { "type": "string" },
                },
                "required": ["code", "params", "message"],
            },
        },
    });
    json!({
        "type": "object",
        "properties": properties,
        "required": ["code", "message", "params", "errors"],
    })
}

/// The validation body of a bulk endpoint: `items` maps each failing item (its index, or its id
/// on `bulk_patch`) to its fields' messages, shaped like `errors`.
pub(crate) fn bulk_validation_errors() -> Value {
    let mut properties = error_properties();
    properties["code"]["const"] = json!("validation");
    let fields = validation_errors()["properties"]["errors"].clone();
    properties["items"] = json!({
        "type": "object",
        "description": "Each failing item (its index in `items`, or its id in `ids`) with its fields' messages. Nothing was written.",
        "additionalProperties": fields,
    });
    json!({
        "type": "object",
        "properties": properties,
        "required": ["code", "message", "params", "items"],
    })
}

/// `pagination` of a paginate response (`query::Page::to_json`).
/// `pagination` of a paginate answer; `total` and `lastPage` only when the endpoint counts.
pub(crate) fn pagination(total: bool) -> Value {
    let count = json!({ "type": "integer", "minimum": 0 });
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    let mut add = |name: &'static str, schema: Value| {
        properties.insert(name.to_string(), schema);
        required.push(name);
    };
    if total {
        add("total", count.clone());
        add("lastPage", count.clone());
    }
    add("perPage", count.clone());
    add("currentPage", json!({ "type": "integer", "minimum": 1 }));
    add("from", count.clone());
    add("to", count);
    add("hasNext", json!({ "type": "boolean" }));
    json!({ "type": "object", "properties": properties, "required": required })
}

/// `pagination` of a cursor_paginate answer.
pub(crate) fn cursor_pagination() -> Value {
    let cursor = json!({
        "type": ["string", "null"],
        "description": "Opaque; send it back as is. `null` when there is no page that way.",
    });
    json!({
        "type": "object",
        "properties": {
            "perPage": { "type": "integer", "minimum": 0 },
            "next": cursor, "previous": cursor,
            "hasNext": { "type": "boolean" }, "hasPrevious": { "type": "boolean" },
        },
        "required": ["perPage", "next", "previous", "hasNext", "hasPrevious"],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_types() {
        let age = Column::new("users", "age", ColumnType::Integer).nullable();
        assert_eq!(output(&age), json!({ "type": ["integer", "null"], "format": "int32" }));
        let blob = Column::new("files", "data", ColumnType::Blob);
        assert_eq!(output(&blob)["type"], "array", "bytes are written as a number array");
        let price = Column::new("items", "price", ColumnType::Numeric);
        assert_eq!(output(&price)["type"], "string");
    }
}
