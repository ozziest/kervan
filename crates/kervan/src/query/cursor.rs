//! Keyset (cursor) pagination: the signed cursor and the `WHERE` that starts a page after or
//! before it.
//!
//! A cursor is `base64url(json) "." base64url(mac)`. The JSON holds the order it was made for
//! (`"s": "-created_at,id"`) and the row's values in those columns (`"v": [..]`). The mac is a
//! keyed BLAKE3 hash of the JSON with the app's cursor secret: a client cannot write its own
//! cursor or change one. The values are still converted by column type before they are bound.
//!
//! NULLs sort last in both directions (as every Kervan query does), so the condition has
//! `IS NULL` branches for nullable columns.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use sea_query::{Cond, Condition, Expr, ExprTrait};
use serde_json::{Value, json};

use super::Order;
use crate::error::{ApiError, Halt};
use crate::record::Record;
use crate::schema::Column;
use crate::value::to_typed;

/// The key of the cursor mac, derived from `Api::cursor_secret(..)`.
pub(crate) type CursorKey = [u8; 32];

pub(crate) fn derive_key(secret: &str) -> CursorKey {
    blake3::derive_key("kervan 2026-12-12 cursor pagination", secret.as_bytes())
}

/// `-created_at,id`: the order a cursor belongs to.
pub(crate) fn signature(order: &[(Column, Order)]) -> String {
    order
        .iter()
        .map(|(c, o)| if *o == Order::Desc { format!("-{}", c.name) } else { c.name.to_string() })
        .collect::<Vec<_>>()
        .join(",")
}

/// The cursor of `row` in `order`.
pub(crate) fn encode(key: &CursorKey, order: &[(Column, Order)], row: &Record) -> String {
    let values: Vec<Value> = order
        .iter()
        .map(|(c, _)| row.get(*c).cloned().unwrap_or(Value::Null))
        .collect();
    let payload = json!({ "s": signature(order), "v": values }).to_string();
    let mac = blake3::keyed_hash(key, payload.as_bytes());
    format!("{}.{}", B64.encode(payload), B64.encode(mac.as_bytes()))
}

fn invalid() -> Halt {
    ApiError::bad_request("page.cursor", "The cursor is not valid for this list. Start again from the first page.")
        .into()
}

/// The row values of a cursor, checked: the mac, the order and every value's type. Anything
/// wrong is `400 page.cursor`.
pub(crate) fn decode(key: &CursorKey, order: &[(Column, Order)], raw: &str) -> Result<Vec<Value>, Halt> {
    let (payload, mac) = raw.split_once('.').ok_or_else(invalid)?;
    let payload = B64.decode(payload).map_err(|_| invalid())?;
    let mac: [u8; 32] = B64
        .decode(mac)
        .ok()
        .and_then(|m| m.try_into().ok())
        .ok_or_else(invalid)?;
    // `blake3::Hash` compares in constant time.
    if blake3::keyed_hash(key, &payload) != blake3::Hash::from_bytes(mac) {
        return Err(invalid());
    }
    let payload: Value = serde_json::from_slice(&payload).map_err(|_| invalid())?;
    if payload.get("s").and_then(Value::as_str) != Some(signature(order).as_str()) {
        return Err(invalid());
    }
    let values = payload
        .get("v")
        .and_then(Value::as_array)
        .filter(|v| v.len() == order.len())
        .ok_or_else(invalid)?;
    for ((column, _), value) in order.iter().zip(values) {
        to_typed(*column, value).map_err(|_| invalid())?;
    }
    Ok(values.clone())
}

/// Which side of the cursor the page is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// Rows that come after the cursor in `order` (`?after=`).
    After,
    /// Rows that come before it (`?before=`).
    Before,
}

fn col(column: Column) -> Expr {
    Expr::col((column.table, column.name))
}

/// `column` comes strictly after (or before) `value` in `order`, NULLs last.
fn beyond(column: Column, order: Order, value: &Value, side: Side) -> Result<Option<Condition>, Halt> {
    let forward = (side == Side::After) == (order == Order::Asc);
    if value.is_null() {
        // NULL is the last value: nothing comes after it; every non-NULL comes before it.
        return Ok(match side {
            Side::After => None,
            Side::Before => Some(Cond::all().add(col(column).is_not_null())),
        });
    }
    let typed = to_typed(column, value).map_err(|_| invalid())?;
    let cmp = if forward { col(column).gt(typed) } else { col(column).lt(typed) };
    // Going toward the end of the list also reaches the NULLs (they are last).
    let nulls = column.nullable && side == Side::After;
    Ok(Some(if nulls { Cond::any().add(cmp).add(col(column).is_null()) } else { Cond::all().add(cmp) }))
}

fn equal(column: Column, value: &Value) -> Result<Expr, Halt> {
    if value.is_null() {
        return Ok(col(column).is_null());
    }
    Ok(col(column).eq(to_typed(column, value).map_err(|_| invalid())?))
}

/// The `WHERE` of a page next to the cursor. `order` ends with the primary key, so it is total.
///
/// Without nullable columns and with one direction it is a row comparison,
/// `(created_at, id) < ($1, $2)`, which an index on `(created_at, id)` serves directly. Otherwise
/// `a > $1 OR (a = $1 AND b > $2) OR ..`, with `IS NULL` branches for nullable columns.
pub(crate) fn condition(order: &[(Column, Order)], values: &[Value], side: Side) -> Result<Condition, Halt> {
    let same_direction = order.windows(2).all(|w| w[0].1 == w[1].1);
    let nullable = order.iter().any(|(c, _)| c.nullable);
    if same_direction && !nullable && !order.is_empty() {
        let forward = (side == Side::After) == (order[0].1 == Order::Asc);
        let mut typed = Vec::with_capacity(values.len());
        for ((column, _), value) in order.iter().zip(values) {
            typed.push(Expr::from(to_typed(*column, value).map_err(|_| invalid())?));
        }
        let left = Expr::tuple(order.iter().map(|(c, _)| col(*c)));
        let right = Expr::tuple(typed);
        let cmp = if forward { left.gt(right) } else { left.lt(right) };
        return Ok(Cond::all().add(cmp));
    }
    let mut any = Cond::any();
    for i in 0..order.len() {
        let (column, dir) = order[i];
        let Some(step) = beyond(column, dir, &values[i], side)? else { continue };
        let mut branch = Cond::all();
        for j in 0..i {
            branch = branch.add(equal(order[j].0, &values[j])?);
        }
        any = any.add(branch.add(step));
    }
    Ok(any)
}

/// `-created_at, id` for logs and `--explain`.
pub(crate) fn describe(order: &[(Column, Order)]) -> String {
    signature(order).replace(',', ", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnType;

    const ID: Column = Column::new("posts", "id", ColumnType::BigInt);
    const AT: Column = Column::new("posts", "published_at", ColumnType::Timestamp).nullable();

    fn order() -> Vec<(Column, Order)> {
        vec![(AT, Order::Desc), (ID, Order::Asc)]
    }

    fn row() -> Record {
        Record::new()
            .with(AT, "2026-01-02T03:04:05.000000Z")
            .with(ID, 7)
    }

    #[test]
    fn round_trip() {
        let key = derive_key("a secret of at least thirty-two bytes!!");
        let cursor = encode(&key, &order(), &row());
        let values = decode(&key, &order(), &cursor).expect("valid");
        assert_eq!(values, vec![json!("2026-01-02T03:04:05.000000Z"), json!(7)]);
    }

    #[test]
    fn refuses_tampering_other_keys_and_other_orders() {
        let key = derive_key("a secret of at least thirty-two bytes!!");
        let cursor = encode(&key, &order(), &row());
        let other = derive_key("another secret of thirty-two bytes!!!!");
        assert!(decode(&other, &order(), &cursor).is_err());
        let (_, mac) = cursor.split_once('.').expect("dot");
        let forged = format!("{}.{mac}", B64.encode(r#"{"s":"-published_at,id","v":[null,1]}"#));
        assert!(decode(&key, &order(), &forged).is_err());
        assert!(decode(&key, &[(ID, Order::Asc)], &cursor).is_err());
        assert!(decode(&key, &order(), "garbage").is_err());
        assert!(decode(&key, &order(), "").is_err());
    }

    #[test]
    fn refuses_a_signed_value_of_the_wrong_type() {
        let key = derive_key("a secret of at least thirty-two bytes!!");
        let payload = r#"{"s":"-published_at,id","v":["2026-01-02T03:04:05.000000Z","x"]}"#;
        let mac = blake3::keyed_hash(&key, payload.as_bytes());
        let cursor = format!("{}.{}", B64.encode(payload), B64.encode(mac.as_bytes()));
        assert!(decode(&key, &order(), &cursor).is_err());
    }
}
