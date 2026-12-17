use serde_json::Value;

use crate::error::Halt;
use crate::schema::Column;
use crate::value::{SqlValue, to_typed};

/// Converts a value that came from **code** (a hook or handler), not from the client. A mismatch
/// is a programmer error: 500 with an explanation in the log.
/// The caller checks that the column belongs to its query.
pub(crate) fn code_value(op: &str, column: Column, value: &Value) -> Result<SqlValue, Halt> {
    to_typed(column, value)
        .map_err(|_| Halt::internal(format!("{op}: {} is {:?}, got {value}", column.qualified(), column.ty)))
}
