//! What a built-in rule means as JSON Schema, for the OpenAPI document. A rule that has no
//! schema form (`custom`, `same`, `different`, `nullable`) carries none; the document still
//! names it in the field's description.

use serde_json::Value;

/// The JSON types a rule can demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JsonType {
    String,
    Integer,
    Number,
    Boolean,
    Array,
}

impl JsonType {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            JsonType::String => "string",
            JsonType::Integer => "integer",
            JsonType::Number => "number",
            JsonType::Boolean => "boolean",
            JsonType::Array => "array",
        }
    }
}

/// One rule, as the document describes it. Each variant says exactly what the rule's check
/// accepts; the `openapi` module turns it into keywords for the column's JSON type.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RuleDoc {
    /// Not missing, not `null`, not a blank string, not an empty array.
    Required,
    /// `string()`, `integer()`, `numeric()`, `boolean()`.
    Type(JsonType),
    /// Characters of a string, value of a number, items of an array.
    Min(i64),
    Max(i64),
    /// A string in this JSON Schema format (`email`, `uuid`).
    Format(&'static str),
    /// `date()`: `YYYY-MM-DD` or an RFC 3339 timestamp.
    Date,
    /// A string matching this pattern (`regex(..)`, `alpha()`, ...).
    Pattern(String),
    /// `in_list(..)`.
    OneOf(Vec<Value>),
    /// `not_in(..)`.
    NoneOf(Vec<Value>),
    /// `distinct()`: no two items of an array are equal.
    UniqueItems,
}

impl RuleDoc {
    /// Rules whose check fails on anything but a string.
    pub(crate) fn needs_string(&self) -> bool {
        matches!(self, RuleDoc::Format(_) | RuleDoc::Date | RuleDoc::Pattern(_))
    }
}
