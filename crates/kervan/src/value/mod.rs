//! Schema-typed conversion. Every value that reaches SQL goes through [`to_typed`], which uses
//! the column's generated `ColumnType`. Wrong client input becomes a 400 before any SQL runs, and
//! Postgres always receives correctly typed parameters.

mod convert;
mod time;

pub(crate) use convert::enum_value;
pub use convert::{TypeError, to_typed};
pub use time::{format_date, format_time, format_timestamp, now, parse_date, parse_time, parse_timestamp};

/// A database value ready to be bound as a SQL parameter.
pub type SqlValue = sea_query::Value;
