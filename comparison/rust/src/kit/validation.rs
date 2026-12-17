//! Request bodies: picking the fillable fields, validation rules, and column type checks.

use serde_json::{Map, Value, json};

use super::error::{ApiError, ApiResult};
use super::i18n::{Lang, Message};
use crate::schema::{Column, ColumnType, Table};

pub type Form = Map<String, Value>;

/// A validation rule. Every rule skips a missing or null value, except `Required`.
#[derive(Clone, Copy, Debug)]
pub enum Rule {
    Required,
    Integer,
    Email,
    Min(i64),
    Max(i64),
    Between(i64, i64),
}

/// Rules per field, in the order they are checked and reported.
pub type Rules = Vec<(&'static str, Vec<Rule>)>;

enum Measure {
    Chars(i64),
    Number(f64),
}

fn measure(value: &Value) -> Option<Measure> {
    match value {
        Value::String(s) => Some(Measure::Chars(s.chars().count() as i64)),
        Value::Number(n) => n.as_f64().map(Measure::Number),
        _ => None,
    }
}

impl Rule {
    fn check(self, field: &str, value: Option<&Value>) -> Option<Message> {
        let value = match (self, value) {
            (Rule::Required, None | Some(Value::Null)) => return Some(Message::new("required", field)),
            (Rule::Required, Some(Value::String(s))) if s.trim().is_empty() => {
                return Some(Message::new("required", field));
            }
            (_, None | Some(Value::Null)) => return None,
            (_, Some(value)) => value,
        };
        let below = |n: i64| match measure(value) {
            Some(Measure::Chars(c)) if c < n => Some("chars"),
            Some(Measure::Number(x)) if x < n as f64 => Some("number"),
            _ => None,
        };
        let above = |n: i64| match measure(value) {
            Some(Measure::Chars(c)) if c > n => Some("chars"),
            Some(Measure::Number(x)) if x > n as f64 => Some("number"),
            _ => None,
        };
        match self {
            Rule::Required => None,
            Rule::Integer => (!(value.is_i64() || value.is_u64())).then(|| Message::new("integer", field)),
            Rule::Email => (!value.as_str().is_some_and(is_email)).then(|| Message::new("email", field)),
            Rule::Min(n) => below(n).map(|kind| Message::new(min_key(kind), field).with("n", n)),
            Rule::Max(n) => above(n).map(|kind| Message::new(max_key(kind), field).with("n", n)),
            Rule::Between(low, high) => (below(low).is_some() || above(high).is_some()).then(|| {
                Message::new("between", field)
                    .with("low", low)
                    .with("high", high)
            }),
        }
    }
}

fn min_key(kind: &str) -> &'static str {
    if kind == "chars" { "min.chars" } else { "min.number" }
}

fn max_key(kind: &str) -> &'static str {
    if kind == "chars" { "max.chars" } else { "max.number" }
}

fn is_email(s: &str) -> bool {
    let mut parts = s.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(local), Some(domain), None) => {
            !local.is_empty()
                && !s.contains(char::is_whitespace)
                && domain.split('.').count() >= 2
                && domain.split('.').all(|label| !label.is_empty())
        }
        _ => false,
    }
}

/// The value fits the column's type, or why not.
pub fn type_error(column: &Column, value: &Value) -> Option<Message> {
    let field = column.name;
    if value.is_null() {
        return (!column.nullable).then(|| Message::new("type.null", field));
    }
    match column.ty {
        ColumnType::BigInt => value
            .as_i64()
            .is_none()
            .then(|| Message::new("type.integer", field)),
        ColumnType::Integer => match value.as_i64() {
            None => Some(Message::new("type.integer", field)),
            Some(n) if i32::try_from(n).is_err() => Some(Message::new("type.int32", field)),
            Some(_) => None,
        },
        ColumnType::Boolean => (!value.is_boolean()).then(|| Message::new("type.boolean", field)),
        ColumnType::Timestamp => value
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .is_none()
            .then(|| Message::new("type.timestamp", field)),
        ColumnType::Text | ColumnType::Varchar(_) => match (value.as_str(), column.ty) {
            (None, _) => Some(Message::new("type.string", field)),
            (Some(s), ColumnType::Varchar(max)) if s.chars().count() > max => {
                Some(Message::new("type.max_chars", field).with("max", max))
            }
            _ => None,
        },
    }
}

/// The request body as JSON; an empty body is `null`. Not JSON: 400.
pub fn json_body(body: &[u8]) -> ApiResult<Value> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(body).map_err(|_| ApiError::BadJson)
}

/// The fillable fields of the body. With `reject_unknown`, any other key is a 400.
pub fn pick(body: &Value, fillable: &[&str], lang: Lang, reject_unknown: bool) -> ApiResult<Form> {
    let empty = Form::new();
    let body = match body {
        Value::Null => &empty,
        Value::Object(map) => map,
        _ => return Err(ApiError::bad_request("The request body must be a JSON object.")),
    };
    if reject_unknown {
        let errors: Map<String, Value> = body
            .keys()
            .filter(|key| !fillable.contains(&key.as_str()))
            .map(|key| (key.clone(), json!([Message::new("not_allowed", key).render(lang)])))
            .collect();
        if !errors.is_empty() {
            return Err(ApiError::Validation(errors));
        }
    }
    Ok(fillable
        .iter()
        .filter_map(|name| body.get(*name).map(|v| (name.to_string(), v.clone())))
        .collect())
}

/// Rules see `subject` (the form, or for PATCH the stored row with the form on top); the types
/// of every sent value are checked too. Every problem is reported at once.
pub fn validate(table: &Table, rules: &Rules, form: &Form, subject: &Form, lang: Lang) -> ApiResult<()> {
    let mut errors: Map<String, Value> = Map::new();
    let mut add = |field: &str, message: Message| {
        let text = Value::from(message.render(lang));
        if let Value::Array(list) = errors.entry(field.to_string()).or_insert_with(|| json!([])) {
            if !list.contains(&text) {
                list.push(text);
            }
        }
    };
    for (field, list) in rules {
        for rule in list {
            if let Some(message) = rule.check(field, subject.get(*field)) {
                add(field, message);
            }
        }
    }
    for (key, value) in form {
        if let Some(message) = table
            .column(key)
            .and_then(|column| type_error(column, value))
        {
            add(key, message);
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(ApiError::Validation(errors)) }
}

/// `2026-12-11T10:38:59.398620Z`: what the API stores and shows.
pub fn now() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.6fZ")
        .to_string()
}
