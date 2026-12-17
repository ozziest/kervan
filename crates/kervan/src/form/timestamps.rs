use serde_json::Value;

use crate::record::Record;
use crate::schema::Column;
use crate::value::{format_timestamp, now};

/// Sets every column in `columns` to the current UTC time.
pub fn stamp(form: &mut Record, columns: &[Column]) {
    let at = Value::from(format_timestamp(&now()));
    for column in columns {
        form.set(*column, at.clone());
    }
}
