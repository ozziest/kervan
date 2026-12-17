//! Typed reads. Errors explain the fix; they are programmer errors (500, logged).

use serde_json::Value;

use super::Record;
use crate::error::Halt;
use crate::schema::Column;

impl Record {
    /// Raw value. `None` when the key is missing. `Some(Value::Null)` when it is `null`.
    pub fn get(&self, column: Column) -> Option<&Value> {
        self.map.get(column.name)
    }

    pub fn opt_str(&self, column: Column) -> Result<Option<&str>, Halt> {
        self.opt(column, "string", Value::as_str)
    }

    pub fn opt_i64(&self, column: Column) -> Result<Option<i64>, Halt> {
        self.opt(column, "integer", Value::as_i64)
    }

    pub fn opt_f64(&self, column: Column) -> Result<Option<f64>, Halt> {
        self.opt(column, "number", Value::as_f64)
    }

    pub fn opt_bool(&self, column: Column) -> Result<Option<bool>, Halt> {
        self.opt(column, "boolean", Value::as_bool)
    }

    pub fn require_str(&self, column: Column) -> Result<&str, Halt> {
        self.opt_str(column)?.ok_or_else(|| missing(column))
    }

    pub fn require_i64(&self, column: Column) -> Result<i64, Halt> {
        self.opt_i64(column)?.ok_or_else(|| missing(column))
    }

    pub fn require_f64(&self, column: Column) -> Result<f64, Halt> {
        self.opt_f64(column)?.ok_or_else(|| missing(column))
    }

    pub fn require_bool(&self, column: Column) -> Result<bool, Halt> {
        self.opt_bool(column)?.ok_or_else(|| missing(column))
    }

    fn opt<'a, T>(
        &'a self,
        column: Column,
        expected: &str,
        read: impl Fn(&'a Value) -> Option<T>,
    ) -> Result<Option<T>, Halt> {
        match self.map.get(column.name) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => read(value).map(Some).ok_or_else(|| {
                Halt::internal(format!("{} expected {expected}, got {}", column.qualified(), kind(value)))
            }),
        }
    }
}

fn missing(column: Column) -> Halt {
    Halt::internal(format!(
        "{} is missing or null. If the client must send it, add `required()` to its validation rules; \
         if it is optional, use `opt_*` instead of `require_*`.",
        column.qualified()
    ))
}

pub(super) fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use crate::record::Record;
    use crate::schema::{Column, ColumnType};
    use serde_json::Value;

    const EMAIL: Column = Column::new("users", "email", ColumnType::Text);
    const AGE: Column = Column::new("users", "age", ColumnType::Integer);

    #[test]
    fn three_levels() {
        let r = Record::new().with(EMAIL, "a@b.c").with(AGE, "x");
        assert_eq!(r.require_str(EMAIL).ok(), Some("a@b.c"));
        assert!(r.opt_i64(AGE).is_err(), "wrong type is an error, not None");
        let empty = Record::new().with(AGE, Value::Null);
        assert_eq!(empty.opt_i64(AGE).ok(), Some(None));
        let err = empty
            .require_str(EMAIL)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("users.email is missing or null"), "{err}");
    }
}
