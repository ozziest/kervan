use std::str::FromStr;

use serde_json::Value as Json;

use super::SqlValue as Sea;
use crate::i18n::Message;
use crate::schema::{Column, ColumnType};

/// Why a value does not fit its column: `msg` is the validation message (code `type.integer`
/// ..), `message()` its English text (`The age must be an integer.`). Boxed: it travels in
/// `Result`s.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeError {
    pub column: Column,
    pub msg: Box<Message>,
}

impl TypeError {
    fn new(column: Column, msg: Message) -> Self {
        Self { column, msg: Box::new(msg) }
    }

    pub fn message(&self) -> String {
        self.msg.english()
    }
}

/// Converts a JSON value to the SQL value of `column`'s type.
///
/// | Type | Accepts | Rejects with |
/// |---|---|---|
/// | Integer | JSON integer in i32 range | `must be an integer` / `must be a 32-bit integer` |
/// | BigInt | JSON integer | `must be an integer` |
/// | Real | JSON number | `must be a number` |
/// | Boolean | `true`/`false` | `must be true or false` |
/// | Text | string | `must be a string` |
/// | Varchar(n) | string of at most n characters | `must be at most n characters` |
/// | Timestamp | RFC 3339 string | `must be an RFC 3339 timestamp` |
/// | Date | `YYYY-MM-DD`, years 1000–9999 | `must be a date` |
/// | Time | `HH:MM`, `HH:MM:SS`, `HH:MM:SS.ffffff` | `must be a time of day` |
/// | Uuid | UUID string | `must be a UUID` |
/// | Numeric | decimal string or number | `must be a decimal number` |
/// | Json | anything | – |
/// | Blob | nothing (not over JSON) | `binary data is not supported` |
///
/// `null` is accepted only for nullable columns.
pub fn to_typed(column: Column, value: &Json) -> Result<Sea, TypeError> {
    let bad = |key: &'static str| TypeError::new(column, Message::new(key).with("field", column.name));
    if value.is_null() {
        if !column.nullable {
            return Err(bad("type.null"));
        }
        return Ok(null_of(column.ty));
    }
    Ok(match column.ty {
        ColumnType::Integer => {
            let n = value.as_i64().ok_or_else(|| bad("type.integer"))?;
            Sea::Int(Some(i32::try_from(n).map_err(|_| bad("type.int32"))?))
        }
        ColumnType::BigInt => Sea::BigInt(Some(value.as_i64().ok_or_else(|| bad("type.integer"))?)),
        ColumnType::Real => Sea::Double(Some(value.as_f64().ok_or_else(|| bad("type.number"))?)),
        ColumnType::Boolean => Sea::Bool(Some(value.as_bool().ok_or_else(|| bad("type.boolean"))?)),
        ColumnType::Text => Sea::String(Some(
            value
                .as_str()
                .ok_or_else(|| bad("type.string"))?
                .to_string(),
        )),
        ColumnType::Varchar(max) => {
            let s = value.as_str().ok_or_else(|| bad("type.string"))?;
            if s.chars().count() > usize::try_from(max).unwrap_or(usize::MAX) {
                return Err(TypeError::new(
                    column,
                    Message::new("type.max_chars")
                        .with("field", column.name)
                        .with("max", max),
                ));
            }
            Sea::String(Some(s.to_string()))
        }
        ColumnType::Timestamp => {
            let s = value.as_str().ok_or_else(|| bad("type.timestamp"))?;
            Sea::ChronoDateTimeUtc(Some(super::parse_timestamp(s).ok_or_else(|| bad("type.timestamp"))?))
        }
        ColumnType::Date => {
            let s = value.as_str().ok_or_else(|| bad("type.date"))?;
            Sea::ChronoDate(Some(super::parse_date(s).ok_or_else(|| bad("type.date"))?))
        }
        ColumnType::Time => {
            let s = value.as_str().ok_or_else(|| bad("type.time"))?;
            Sea::ChronoTime(Some(super::parse_time(s).ok_or_else(|| bad("type.time"))?))
        }
        ColumnType::Uuid => {
            let s = value.as_str().ok_or_else(|| bad("type.uuid"))?;
            Sea::Uuid(Some(uuid::Uuid::parse_str(s).map_err(|_| bad("type.uuid"))?))
        }
        ColumnType::Numeric => {
            let parsed = match value {
                Json::String(s) => rust_decimal::Decimal::from_str(s).ok(),
                Json::Number(n) => rust_decimal::Decimal::from_str(&n.to_string()).ok(),
                _ => None,
            };
            Sea::Decimal(Some(parsed.ok_or_else(|| bad("type.decimal"))?))
        }
        ColumnType::Json => Sea::Json(Some(Box::new(value.clone()))),
        ColumnType::Blob => {
            return Err(bad("type.blob"));
        }
        // Exactly one of the values, case included: MySQL would accept another case and store
        // the declared one, PostgreSQL would refuse it. Exact is the same answer on both.
        ColumnType::Enum(crate::schema::EnumType { type_name, values }) => {
            let s = value
                .as_str()
                .filter(|s| values.contains(s))
                .ok_or_else(|| {
                    TypeError::new(
                        column,
                        Message::new("type.enum")
                            .with("field", column.name)
                            .with("values", values.to_vec()),
                    )
                })?;
            enum_value(type_name, s)
        }
    })
}

fn null_of(ty: ColumnType) -> Sea {
    match ty {
        ColumnType::Integer => Sea::Int(None),
        ColumnType::BigInt => Sea::BigInt(None),
        ColumnType::Real => Sea::Double(None),
        ColumnType::Boolean => Sea::Bool(None),
        ColumnType::Text | ColumnType::Varchar(_) => Sea::String(None),
        ColumnType::Timestamp => Sea::ChronoDateTimeUtc(None),
        ColumnType::Date => Sea::ChronoDate(None),
        ColumnType::Time => Sea::ChronoTime(None),
        ColumnType::Uuid => Sea::Uuid(None),
        ColumnType::Numeric => Sea::Decimal(None),
        ColumnType::Json => Sea::Json(None),
        ColumnType::Blob => Sea::Bytes(None),
        ColumnType::Enum(e) if !e.type_name.is_empty() => Sea::Enum(sea_query::OptionEnum::None(e.type_name.into())),
        ColumnType::Enum(_) => Sea::String(None),
    }
}

/// A PostgreSQL enum value carries its type, so the query says `$1::"type_name"` (PostgreSQL
/// refuses a text parameter for an enum column). Without a type name (MySQL) it is plain text.
pub(crate) fn enum_value(type_name: &'static str, value: &str) -> Sea {
    if type_name.is_empty() {
        return Sea::String(Some(value.to_string()));
    }
    Sea::Enum(sea_query::OptionEnum::Some(Box::new(sea_query::Enum {
        type_name: type_name.into(),
        value: value.to_string().into(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn col(ty: ColumnType) -> Column {
        Column::new("t", "c", ty)
    }

    fn msg(ty: ColumnType, v: Json) -> String {
        to_typed(col(ty), &v)
            .err()
            .map(|e| e.message())
            .unwrap_or_default()
    }

    #[test]
    fn integers() {
        assert_eq!(to_typed(col(ColumnType::Integer), &json!(5)).ok(), Some(Sea::Int(Some(5))));
        assert_eq!(msg(ColumnType::Integer, json!("5")), "The c must be an integer.");
        assert_eq!(msg(ColumnType::Integer, json!(1.5)), "The c must be an integer.");
        assert_eq!(msg(ColumnType::Integer, json!(3_000_000_000_i64)), "The c must be a 32-bit integer.");
        assert_eq!(
            to_typed(col(ColumnType::BigInt), &json!(3_000_000_000_i64)).ok(),
            Some(Sea::BigInt(Some(3_000_000_000)))
        );
    }

    #[test]
    fn strings_and_lengths() {
        assert_eq!(msg(ColumnType::Varchar(3), json!("abcd")), "The c must be at most 3 characters.");
        assert!(to_typed(col(ColumnType::Varchar(3)), &json!("çşğ")).is_ok(), "counts characters, not bytes");
        assert_eq!(msg(ColumnType::Text, json!(1)), "The c must be a string.");
    }

    #[test]
    fn nulls() {
        assert_eq!(msg(ColumnType::Text, Json::Null), "The c field cannot be null.");
        assert_eq!(to_typed(col(ColumnType::Text).nullable(), &Json::Null).ok(), Some(Sea::String(None)));
    }

    #[test]
    fn special_types() {
        assert!(to_typed(col(ColumnType::Timestamp), &json!("2026-01-02T03:04:05+03:00")).is_ok());
        assert!(to_typed(col(ColumnType::Date), &json!("2026-01-02")).is_ok());
        assert_eq!(
            msg(ColumnType::Date, json!("2026-01-02T00:00:00Z")),
            "The c must be a date (YYYY-MM-DD, years 1000 to 9999)."
        );
        assert!(to_typed(col(ColumnType::Time), &json!("09:15")).is_ok());
        assert_eq!(
            msg(ColumnType::Time, json!("25:00")),
            "The c must be a time of day (HH:MM, HH:MM:SS or HH:MM:SS.ffffff)."
        );
        assert_eq!(msg(ColumnType::Timestamp, json!("yesterday")), "The c must be an RFC 3339 timestamp.");
        assert_eq!(msg(ColumnType::Uuid, json!("nope")), "The c must be a UUID.");
        assert!(to_typed(col(ColumnType::Numeric), &json!("12.50")).is_ok());
        assert_eq!(msg(ColumnType::Numeric, json!("12,5")), "The c must be a decimal number.");
        assert_eq!(msg(ColumnType::Boolean, json!(1)), "The c must be true or false.");
        assert!(to_typed(col(ColumnType::Json), &json!({"a": [1]})).is_ok());
        assert!(to_typed(col(ColumnType::Blob), &json!("x")).is_err());
    }
}
