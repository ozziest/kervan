//! `Record`: one row or one form, as a column → JSON value map.

mod read;
mod typed;

pub use typed::{ColumnValue, FromRecord, IntoRecord, Row};

use serde_json::{Map, Value};

use crate::schema::Column;

/// One row (`ctx.item`) or one form (`ctx.form`). Keys are column names.
///
/// Reading has three levels (see `read.rs`): `get` (raw), `opt_*` (missing is `None`, wrong type
/// is an error) and `require_*` (missing or wrong type is an error). There is deliberately no
/// method that turns a wrong type into `None` or a default value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    map: Map<String, Value>,
}

impl Record {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_map(map: Map<String, Value>) -> Self {
        Self { map }
    }

    /// Builder form of [`Record::set`], handy in tests: `Record::new().with(users::NAME, "Ada")`.
    pub fn with(mut self, column: Column, value: impl Into<Value>) -> Self {
        self.set(column, value);
        self
    }

    /// Sets a column value. In a form, the key must stay a real column; values are converted to
    /// the column type before SQL runs.
    pub fn set(&mut self, column: Column, value: impl Into<Value>) {
        self.map.insert(column.name.to_string(), value.into());
    }

    /// Removes a column. Returns the old value.
    /// Removes a field; the other fields keep their order.
    pub fn remove(&mut self, column: Column) -> Option<Value> {
        self.map.shift_remove(column.name)
    }

    /// Adds a computed field that is not a column. Only for output: if it ends up in a form,
    /// the insert/update refuses to run (500), because only schema columns may become SQL.
    pub fn set_extra(&mut self, name: impl Into<String>, value: impl Into<Value>) {
        self.map.insert(name.into(), value.into());
    }

    /// Removes a field that is not a column (see `set_extra`).
    pub(crate) fn take_extra(&mut self, name: &str) -> Option<Value> {
        self.map.shift_remove(name)
    }

    /// True when the column key is present (even if its value is `null`).
    pub fn contains(&self, column: Column) -> bool {
        self.map.contains_key(column.name)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Field names, in insertion order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.map.keys().map(String::as_str)
    }

    pub fn as_map(&self) -> &Map<String, Value> {
        &self.map
    }

    /// The record as a JSON object.
    pub fn to_json(&self) -> Value {
        Value::Object(self.map.clone())
    }

    pub fn into_json(self) -> Value {
        Value::Object(self.map)
    }

    /// Raw access by name; prefer the column-based methods.
    pub fn get_named(&self, name: &str) -> Option<&Value> {
        self.map.get(name)
    }

    /// A copy of this record with `other`'s fields on top (`patch` validates `item.merged(&form)`).
    pub fn merged(&self, other: &Record) -> Record {
        let mut map = self.map.clone();
        for (key, value) in &other.map {
            map.insert(key.clone(), value.clone());
        }
        Record { map }
    }
}
