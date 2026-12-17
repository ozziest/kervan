//! Typed rows: the structs `kervan schema pull` writes when `kervan.toml` has a `[structs]`
//! section. `Record` stays the way data moves; a struct is a typed view of it:
//!
//! ```ignore
//! let user: User = ctx.item.read()?;            // every column, by its type
//! let sent: UserForm = ctx.form.read()?;        // only what was sent (patch!)
//! ctx.form.write(UserForm { name: Some("Ada".into()), ..UserForm::default() });
//! ```

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

use super::Record;
use super::read::kind;
use crate::error::Halt;
use crate::schema::{Column, Table};

/// A Rust value that a column holds. Implemented for the types `schema pull` uses.
pub trait ColumnValue: Sized {
    /// From the JSON form a `Record` keeps (timestamps, UUIDs and decimals are strings).
    fn from_json(value: &Value) -> Option<Self>;
    /// Back to that JSON form.
    fn to_json(&self) -> Value;
    /// For error messages.
    const EXPECTED: &'static str;
}

macro_rules! plain {
    ($ty:ty, $expected:literal, $read:expr) => {
        impl ColumnValue for $ty {
            const EXPECTED: &'static str = $expected;
            fn from_json(value: &Value) -> Option<Self> {
                $read(value)
            }
            fn to_json(&self) -> Value {
                Value::from(self.clone())
            }
        }
    };
}

plain!(i64, "integer", Value::as_i64);
plain!(i32, "32-bit integer", |v: &Value| v.as_i64().and_then(|i| i32::try_from(i).ok()));
plain!(f64, "number", Value::as_f64);
plain!(bool, "boolean", Value::as_bool);
plain!(String, "string", |v: &Value| v.as_str().map(String::from));

impl ColumnValue for DateTime<Utc> {
    const EXPECTED: &'static str = "RFC 3339 timestamp";
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().and_then(crate::value::parse_timestamp)
    }
    fn to_json(&self) -> Value {
        Value::from(self.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
    }
}

impl ColumnValue for chrono::NaiveDate {
    const EXPECTED: &'static str = "date (YYYY-MM-DD)";
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().and_then(crate::value::parse_date)
    }
    fn to_json(&self) -> Value {
        Value::from(crate::value::format_date(self))
    }
}

impl ColumnValue for chrono::NaiveTime {
    const EXPECTED: &'static str = "time of day (HH:MM:SS)";
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().and_then(crate::value::parse_time)
    }
    fn to_json(&self) -> Value {
        Value::from(crate::value::format_time(self))
    }
}

impl ColumnValue for Uuid {
    const EXPECTED: &'static str = "UUID";
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().and_then(|s| Uuid::parse_str(s).ok())
    }
    fn to_json(&self) -> Value {
        Value::from(self.to_string())
    }
}

impl ColumnValue for Decimal {
    const EXPECTED: &'static str = "decimal";
    fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::String(s) => s.parse().ok(),
            Value::Number(n) => n.to_string().parse().ok(),
            _ => None,
        }
    }
    fn to_json(&self) -> Value {
        Value::from(self.to_string())
    }
}

impl ColumnValue for Value {
    const EXPECTED: &'static str = "JSON value";
    fn from_json(value: &Value) -> Option<Self> {
        Some(value.clone())
    }
    fn to_json(&self) -> Value {
        self.clone()
    }
}

impl ColumnValue for Vec<u8> {
    const EXPECTED: &'static str = "byte array";
    fn from_json(value: &Value) -> Option<Self> {
        value
            .as_array()?
            .iter()
            .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
            .collect()
    }
    fn to_json(&self) -> Value {
        Value::from(self.clone())
    }
}

/// `null` is `None`.
impl<T: ColumnValue> ColumnValue for Option<T> {
    const EXPECTED: &'static str = T::EXPECTED;
    fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(None),
            other => T::from_json(other).map(Some),
        }
    }
    fn to_json(&self) -> Value {
        self.as_ref().map_or(Value::Null, T::to_json)
    }
}

/// A typed view built from a `Record`: a row struct (`User`) or a form struct (`UserForm`).
pub trait FromRecord: Sized {
    fn from_record(record: &Record) -> Result<Self, Halt>;
}

/// A form struct: its `Some` fields are written into a `Record`.
pub trait IntoRecord {
    fn write_into(&self, record: &mut Record);
}

/// A row struct of one table (generated).
pub trait Row: FromRecord {
    const TABLE: &'static Table;
}

impl Record {
    /// This record as a typed struct: `let user: User = ctx.item.read()?;`. A missing column or
    /// a value of another type is a 500 that names the column (a programmer error: rows come
    /// from the database).
    pub fn read<T: FromRecord>(&self) -> Result<T, Halt> {
        T::from_record(self)
    }

    /// Sets every `Some` field of a form struct (appends over what is there):
    /// `ctx.form.write(UserForm { name: Some("Ada".into()), ..UserForm::default() });`.
    pub fn write(&mut self, form: &impl IntoRecord) {
        form.write_into(self);
    }

    /// One column, typed. For generated code; hand-written code reads with `read()`.
    #[doc(hidden)]
    pub fn column<T: ColumnValue>(&self, column: Column) -> Result<T, Halt> {
        let value = self.get(column).unwrap_or(&Value::Null);
        T::from_json(value).ok_or_else(|| wrong(column, T::EXPECTED, value))
    }

    /// One column if it was sent (`None` when the key is missing), typed. For generated code.
    #[doc(hidden)]
    pub fn sent<T: ColumnValue>(&self, column: Column) -> Result<Option<T>, Halt> {
        match self.get(column) {
            None => Ok(None),
            Some(value) => T::from_json(value)
                .map(Some)
                .ok_or_else(|| wrong(column, T::EXPECTED, value)),
        }
    }

    /// Sets `column` when `value` is `Some`. For generated code.
    #[doc(hidden)]
    pub fn put<T: ColumnValue>(&mut self, column: Column, value: &Option<T>) {
        if let Some(value) = value {
            self.set(column, value.to_json());
        }
    }
}

fn wrong(column: Column, expected: &str, value: &Value) -> Halt {
    Halt::internal(format!(
        "{} expected {expected}, got {}. If the schema changed, run `kervan schema pull`.",
        column.qualified(),
        kind(value)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnType;
    use serde_json::json;

    const ID: Column = Column::new("users", "id", ColumnType::BigInt);
    const AGE: Column = Column::new("users", "age", ColumnType::Integer).nullable();
    const AT: Column = Column::new("users", "at", ColumnType::Timestamp);
    const TABLE: Table = Table::new("users", ID, &[ID, AGE, AT]);

    #[derive(Debug, PartialEq)]
    struct User {
        id: i64,
        age: Option<i32>,
        at: DateTime<Utc>,
    }
    impl FromRecord for User {
        fn from_record(r: &Record) -> Result<Self, Halt> {
            Ok(Self { id: r.column(ID)?, age: r.column(AGE)?, at: r.column(AT)? })
        }
    }
    impl Row for User {
        const TABLE: &'static Table = &TABLE;
    }

    #[derive(Default)]
    struct UserForm {
        age: Option<Option<i32>>,
    }
    impl FromRecord for UserForm {
        fn from_record(r: &Record) -> Result<Self, Halt> {
            Ok(Self { age: r.sent(AGE)? })
        }
    }
    impl IntoRecord for UserForm {
        fn write_into(&self, r: &mut Record) {
            r.put(AGE, &self.age);
        }
    }

    #[test]
    fn reads_and_writes() {
        let record = Record::new()
            .with(ID, 7)
            .with(AGE, Value::Null)
            .with(AT, "2026-12-10T22:00:00Z");
        let user: User = record.read().unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!((user.id, user.age), (7, None));
        assert!(Record::new().with(ID, "x").read::<User>().is_err(), "wrong type is an error");

        let sent: UserForm = Record::new().read().unwrap_or_default();
        assert_eq!(sent.age, None, "not sent");
        let sent: UserForm = Record::new()
            .with(AGE, Value::Null)
            .read()
            .unwrap_or_default();
        assert_eq!(sent.age, Some(None), "sent as null");

        let mut form = Record::new();
        form.write(&UserForm { age: Some(Some(36)) });
        assert_eq!(form.into_json(), json!({ "age": 36 }));
        assert_eq!(<User as Row>::TABLE.name, "users");
    }

    #[test]
    fn values_round_trip() {
        let at: DateTime<Utc> = ColumnValue::from_json(&json!("2026-12-10T22:00:00Z")).unwrap_or_default();
        assert_eq!(at.to_json(), json!("2026-12-10T22:00:00Z"));
        assert_eq!(<i32 as ColumnValue>::from_json(&json!(1u64 << 40)), None);
        let d: Decimal = ColumnValue::from_json(&json!("9.90")).unwrap_or_default();
        assert_eq!(d.to_json(), json!("9.90"));
        assert_eq!(<Vec<u8> as ColumnValue>::from_json(&json!([1, 2])), Some(vec![1, 2]));
    }
}
