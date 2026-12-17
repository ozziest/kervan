//! Rules that compare a value with a fixed bound or with another field: dates (`after`,
//! `before`, ..) and numbers (`gt`, `gte`, `lt`, `lte`).

use std::cmp::Ordering;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use super::Rule;
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::Column;
use crate::value::parse_timestamp;

/// `YYYY-MM-DD` (midnight UTC) or an RFC 3339 timestamp, like `date()` accepts.
fn instant(value: &Value) -> Option<DateTime<Utc>> {
    let text = value.as_str()?;
    if let Ok(day) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return day.and_hms_opt(0, 0, 0).map(|t| t.and_utc());
    }
    parse_timestamp(text)
}

#[derive(Clone, Copy)]
enum Want {
    After,
    AfterOrEqual,
    Before,
    BeforeOrEqual,
}

impl Want {
    fn key(self) -> &'static str {
        match self {
            Want::After => "after",
            Want::AfterOrEqual => "after_or_equal",
            Want::Before => "before",
            Want::BeforeOrEqual => "before_or_equal",
        }
    }

    fn holds(self, order: Ordering) -> bool {
        match self {
            Want::After => order == Ordering::Greater,
            Want::AfterOrEqual => order != Ordering::Less,
            Want::Before => order == Ordering::Less,
            Want::BeforeOrEqual => order != Ordering::Greater,
        }
    }
}

fn date_against(want: Want, bound: &'static str) -> Rule {
    let key = want.key();
    let parsed = instant(&Value::from(bound));
    let rule =
        Rule::with_message(format!("{key}({bound:?})"), key, move |field, value, _| match (instant(value), parsed) {
            (Some(at), Some(limit)) if want.holds(at.cmp(&limit)) => Ok(()),
            _ => Err(Message::new(key).with("field", field).with("date", bound)),
        });
    if parsed.is_none() { rule.with_problem(format!("{bound:?} is not a date (YYYY-MM-DD or RFC 3339)")) } else { rule }
}

fn date_against_field(want: Want, other: Column) -> Rule {
    let key = want.key();
    Rule::with_message(format!("{key}({})", other.name), key, move |field, value, record: &Record| {
        // The other field is checked by its own rules; when it is missing or not a date, there
        // is nothing to compare with.
        let Some(limit) = record.get(other).and_then(instant) else {
            return Ok(());
        };
        match instant(value) {
            Some(at) if want.holds(at.cmp(&limit)) => Ok(()),
            _ => Err(Message::new(key)
                .with("field", field)
                .with("date", other.name)),
        }
    })
    .reads(other)
}

/// A date later than `date`: `after("2026-01-01")`. A bound that is not a date is
/// `KERVAN-E004` at startup.
pub fn after(date: &'static str) -> Rule {
    date_against(Want::After, date)
}

/// A date on or after `date`.
pub fn after_or_equal(date: &'static str) -> Rule {
    date_against(Want::AfterOrEqual, date)
}

/// A date earlier than `date`.
pub fn before(date: &'static str) -> Rule {
    date_against(Want::Before, date)
}

/// A date on or before `date`.
pub fn before_or_equal(date: &'static str) -> Rule {
    date_against(Want::BeforeOrEqual, date)
}

/// A date later than the date in `other`: `.field(ENDS_AT, [after_field(STARTS_AT)])`.
pub fn after_field(other: Column) -> Rule {
    date_against_field(Want::After, other)
}

/// A date on or after the date in `other`.
pub fn after_or_equal_field(other: Column) -> Rule {
    date_against_field(Want::AfterOrEqual, other)
}

/// A date earlier than the date in `other`.
pub fn before_field(other: Column) -> Rule {
    date_against_field(Want::Before, other)
}

/// A date on or before the date in `other`.
pub fn before_or_equal_field(other: Column) -> Rule {
    date_against_field(Want::BeforeOrEqual, other)
}

/// Compares two JSON numbers: exactly when both are integers, otherwise as floats.
fn cmp_numbers(a: &serde_json::Number, b: &serde_json::Number) -> Option<Ordering> {
    match (a.as_i64(), b.as_i64()) {
        (Some(x), Some(y)) => Some(x.cmp(&y)),
        _ => a.as_f64()?.partial_cmp(&b.as_f64()?),
    }
}

fn number_against_field(key: &'static str, other: Column, holds: fn(Ordering) -> bool) -> Rule {
    Rule::with_message(format!("{key}({})", other.name), key, move |field, value, record: &Record| {
        let Some(Value::Number(limit)) = record.get(other) else { return Ok(()) };
        match value {
            Value::Number(n) if cmp_numbers(n, limit).is_some_and(holds) => Ok(()),
            _ => Err(Message::new(key)
                .with("field", field)
                .with("other", other.name)),
        }
    })
    .reads(other)
}

/// A number greater than the number in `other`: `.field(MAX_PRICE, [gt(MIN_PRICE)])`.
pub fn gt(other: Column) -> Rule {
    number_against_field("gt", other, |o| o == Ordering::Greater)
}

/// A number greater than or equal to the number in `other`.
pub fn gte(other: Column) -> Rule {
    number_against_field("gte", other, |o| o != Ordering::Less)
}

/// A number less than the number in `other`.
pub fn lt(other: Column) -> Rule {
    number_against_field("lt", other, |o| o == Ordering::Less)
}

/// A number less than or equal to the number in `other`.
pub fn lte(other: Column) -> Rule {
    number_against_field("lte", other, |o| o != Ordering::Greater)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnType;
    use serde_json::json;

    const A: Column = Column::new("t", "a", ColumnType::Text);
    const B: Column = Column::new("t", "b", ColumnType::Text);

    fn ok(rule: &Rule, a: Value, b: Value) -> bool {
        let record = Record::new().with(A, a.clone()).with(B, b);
        rule.run("a", Some(&a), &record).is_ok()
    }

    #[test]
    fn dates() {
        let n = Value::Null;
        assert!(ok(&after("2026-01-01"), json!("2026-01-02"), n.clone()));
        assert!(!ok(&after("2026-01-01"), json!("2026-01-01"), n.clone()));
        assert!(ok(&after_or_equal("2026-01-01"), json!("2026-01-01T00:00:00Z"), n.clone()));
        assert!(ok(&before("2026-01-01"), json!("2025-12-31T23:59:59+00:00"), n.clone()));
        assert!(!ok(&before_or_equal("2026-01-01"), json!("2026-01-02"), n.clone()));
        assert!(!ok(&before("2026-01-01"), json!("not a date"), n));
        assert!(after("tomorrow").problem().is_some());
    }

    #[test]
    fn dates_against_a_field() {
        assert!(ok(&after_field(B), json!("2026-02-01"), json!("2026-01-01")));
        assert!(!ok(&after_field(B), json!("2026-01-01"), json!("2026-01-01")));
        assert!(ok(&after_or_equal_field(B), json!("2026-01-01"), json!("2026-01-01")));
        assert!(ok(&before_field(B), json!("2025-01-01"), json!("2026-01-01")));
        assert!(!ok(&before_or_equal_field(B), json!("2027-01-01"), json!("2026-01-01")));
        assert!(ok(&after_field(B), json!("2026-01-01"), Value::Null), "nothing to compare with");
    }

    #[test]
    fn numbers_against_a_field() {
        assert!(ok(&gt(B), json!(3), json!(2)) && !ok(&gt(B), json!(2), json!(2)));
        assert!(ok(&gte(B), json!(2), json!(2)) && ok(&lt(B), json!(1.5), json!(2)));
        assert!(!ok(&lte(B), json!(3), json!(2)) && !ok(&gt(B), json!("3"), json!(2)));
    }
}
