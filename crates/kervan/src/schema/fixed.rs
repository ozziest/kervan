//! Fixed conditions of a relation: `.where_eq(audiences::TARGET_TYPE, "activities")`.
//!
//! A shared table (`audiences(target_type, target_id, ..)`) serves several tables; a fixed
//! condition says which rows belong to this relation. Every use of the relation adds
//! `AND column = value`, and every write through it sets the column to the value.

use super::table::str_eq;
use super::{Column, ColumnType};
use crate::value::SqlValue;

/// The most fixed conditions one relation may have.
pub const MAX_FIXED: usize = 4;

/// A value written in code, as a `const`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixedValue {
    Text(&'static str),
    Int(i64),
    Bool(bool),
}

/// `column = value`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedEq {
    pub column: Column,
    pub value: FixedValue,
}

impl FixedEq {
    /// The value as JSON (what a row holds, what a hook sees).
    pub fn json(&self) -> serde_json::Value {
        match self.value {
            FixedValue::Text(s) => serde_json::Value::from(s),
            FixedValue::Int(n) => serde_json::Value::from(n),
            FixedValue::Bool(b) => serde_json::Value::from(b),
        }
    }

    /// The value as a bound SQL parameter of the column type. Total: the type was checked while
    /// compiling (`fits`).
    pub(crate) fn sql(&self) -> SqlValue {
        match (self.value, self.column.ty) {
            (FixedValue::Text(s), ColumnType::Enum(e)) => crate::value::enum_value(e.type_name, s),
            (FixedValue::Text(s), _) => SqlValue::String(Some(s.to_string())),
            (FixedValue::Int(n), ColumnType::Integer) => {
                i32::try_from(n).map_or(SqlValue::BigInt(Some(n)), |v| SqlValue::Int(Some(v)))
            }
            (FixedValue::Int(n), _) => SqlValue::BigInt(Some(n)),
            (FixedValue::Bool(b), _) => SqlValue::Bool(Some(b)),
        }
    }

    /// `audiences.target_type = 'activities'`, for `--explain` and errors.
    pub fn describe(&self) -> String {
        self.text(&self.column.qualified())
    }

    /// `target_type = 'activities'`: the column without its table.
    pub(crate) fn describe_name(&self) -> String {
        self.text(self.column.name)
    }

    fn text(&self, column: &str) -> String {
        match self.value {
            FixedValue::Text(s) => format!("{column} = '{s}'"),
            FixedValue::Int(n) => format!("{column} = {n}"),
            FixedValue::Bool(b) => format!("{column} = {b}"),
        }
    }
}

/// Up to [`MAX_FIXED`] conditions, kept in a `const`-friendly array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fixed {
    items: [Option<FixedEq>; MAX_FIXED],
}

impl Fixed {
    pub const EMPTY: Fixed = Fixed { items: [None; MAX_FIXED] };

    pub(crate) const fn push(self, eq: FixedEq) -> Self {
        let mut items = self.items;
        let mut i = 0;
        while i < MAX_FIXED {
            match items[i] {
                Some(other) => assert!(
                    !(str_eq(other.column.table, eq.column.table) && str_eq(other.column.name, eq.column.name)),
                    "Relation::where_eq: the same column is fixed twice"
                ),
                None => {
                    items[i] = Some(eq);
                    return Self { items };
                }
            }
            i += 1;
        }
        panic!("Relation::where_eq: a relation has at most 4 fixed conditions")
    }

    /// Every condition, in the order written.
    pub fn iter(&self) -> impl Iterator<Item = FixedEq> + '_ {
        self.items.iter().flatten().copied()
    }

    /// The conditions on one table's columns.
    pub fn on(&self, table: &'static str) -> impl Iterator<Item = FixedEq> + '_ {
        self.iter().filter(move |eq| eq.column.table == table)
    }

    pub fn is_empty(&self) -> bool {
        self.items[0].is_none()
    }

    /// True when `column` is one of the fixed columns.
    pub fn contains(&self, column: Column) -> bool {
        self.iter().any(|eq| eq.column == column)
    }
}

/// Checked while compiling: the value has the column's type.
pub(crate) const fn fits(column: Column, value: FixedValue) -> bool {
    match (value, column.ty) {
        (FixedValue::Text(_), ColumnType::Text) => true,
        (FixedValue::Text(s), ColumnType::Varchar(max)) => chars(s) <= max as u64,
        (FixedValue::Text(s), ColumnType::Enum(e)) => {
            let mut i = 0;
            while i < e.values.len() {
                if str_eq(e.values[i], s) {
                    return true;
                }
                i += 1;
            }
            false
        }
        (FixedValue::Int(n), ColumnType::Integer) => n >= i32::MIN as i64 && n <= i32::MAX as i64,
        (FixedValue::Int(_), ColumnType::BigInt) => true,
        (FixedValue::Bool(_), ColumnType::Boolean) => true,
        _ => false,
    }
}

/// Characters of a UTF-8 text (bytes that do not continue another one), in `const`.
const fn chars(s: &str) -> u64 {
    let bytes = s.as_bytes();
    let (mut i, mut n) = (0, 0);
    while i < bytes.len() {
        if bytes[i] & 0xC0 != 0x80 {
            n += 1;
        }
        i += 1;
    }
    n
}
