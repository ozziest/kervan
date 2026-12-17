//! Rules about whether a field is there: conditional `required_*`, `present`, `filled`,
//! `prohibited*`, `accepted`, `declined` and `confirmed`. Each of these also runs when the field
//! is missing or `null`, because that is what they look at.

use serde_json::Value;

use super::Rule;
use super::doc::RuleDoc;
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::Column;

fn fail(key: &'static str, field: &str) -> Message {
    Message::new(key).with("field", field)
}

/// Missing, `null`, a blank string or an empty array (what `required` refuses).
pub(super) fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn filled_in(record: &Record, column: Column) -> bool {
    record.get(column).is_some_and(|v| !is_empty(v))
}

fn names(columns: &[Column]) -> String {
    columns
        .iter()
        .map(|c| c.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Column names as a JSON list, for a message's params.
fn name_list(columns: &[Column]) -> Value {
    Value::from(columns.iter().map(|c| c.name).collect::<Vec<_>>())
}

/// A rule that demands the field when `applies(record)` is true.
fn required_when(
    name: String,
    key: &'static str,
    columns: Vec<Column>,
    applies: impl Fn(&Record) -> bool + Send + Sync + 'static,
    params: Vec<(&'static str, Value)>,
) -> Rule {
    let mut rule = Rule::with_message(name, key, move |field, value, record| {
        if applies(record) && is_empty(value) {
            let mut message = fail(key, field);
            for (name, value) in &params {
                message = message.with(name, value.clone());
            }
            Err(message)
        } else {
            Ok(())
        }
    })
    .on_missing();
    for column in columns {
        rule = rule.reads(column);
    }
    rule
}

/// Required when `other` equals `value`: `required_if(users::ROLE, "company")`.
pub fn required_if(other: Column, value: impl Into<Value>) -> Rule {
    let value = value.into();
    let shown = value.to_string();
    let param = value.clone();
    required_when(
        format!("required_if({}, {shown})", other.name),
        "required_if",
        vec![other],
        move |record| record.get(other) == Some(&value),
        vec![("other", Value::from(other.name)), ("value", param)],
    )
}

/// Required unless `other` equals `value`.
pub fn required_unless(other: Column, value: impl Into<Value>) -> Rule {
    let value = value.into();
    let shown = value.to_string();
    let param = value.clone();
    required_when(
        format!("required_unless({}, {shown})", other.name),
        "required_unless",
        vec![other],
        move |record| record.get(other) != Some(&value),
        vec![("other", Value::from(other.name)), ("value", param)],
    )
}

/// Required when any of `others` is filled in.
pub fn required_with(others: impl IntoIterator<Item = Column>) -> Rule {
    let others: Vec<Column> = others.into_iter().collect();
    let list = names(&others);
    let listed = name_list(&others);
    let check = others.clone();
    required_when(
        format!("required_with({list})"),
        "required_with",
        others,
        move |record| check.iter().any(|c| filled_in(record, *c)),
        vec![("others", listed)],
    )
}

/// Required when all of `others` are filled in.
pub fn required_with_all(others: impl IntoIterator<Item = Column>) -> Rule {
    let others: Vec<Column> = others.into_iter().collect();
    let list = names(&others);
    let listed = name_list(&others);
    let check = others.clone();
    required_when(
        format!("required_with_all({list})"),
        "required_with_all",
        others,
        move |record| check.iter().all(|c| filled_in(record, *c)),
        vec![("others", listed)],
    )
}

/// Required when any of `others` is not filled in.
pub fn required_without(others: impl IntoIterator<Item = Column>) -> Rule {
    let others: Vec<Column> = others.into_iter().collect();
    let list = names(&others);
    let listed = name_list(&others);
    let check = others.clone();
    required_when(
        format!("required_without({list})"),
        "required_without",
        others,
        move |record| check.iter().any(|c| !filled_in(record, *c)),
        vec![("others", listed)],
    )
}

/// Required when none of `others` is filled in: `required_without_all([EMAIL, PHONE])` on both
/// says "send at least one of them".
pub fn required_without_all(others: impl IntoIterator<Item = Column>) -> Rule {
    let others: Vec<Column> = others.into_iter().collect();
    let list = names(&others);
    let listed = name_list(&others);
    let check = others.clone();
    required_when(
        format!("required_without_all({list})"),
        "required_without_all",
        others,
        move |record| !check.iter().any(|c| filled_in(record, *c)),
        vec![("others", listed)],
    )
}

/// The key must be in the body; its value may be anything, `null` and `""` included.
pub fn present() -> Rule {
    Rule::with_message("present".into(), "present", |field, _, record| {
        if record.get_named(field).is_some() { Ok(()) } else { Err(fail("present", field)) }
    })
    .on_missing()
}

/// May be left out, but when the key is sent it must not be `null`, blank or empty.
pub fn filled() -> Rule {
    Rule::with_message("filled".into(), "filled", |field, value, record| {
        if record.get_named(field).is_some() && is_empty(value) { Err(fail("filled", field)) } else { Ok(()) }
    })
    .on_missing()
}

/// Must be missing or empty. For a field that is fillable on one endpoint but not to be sent in
/// some case; prefer leaving the column out of `fillable` when that is always true.
pub fn prohibited() -> Rule {
    Rule::with_message("prohibited".into(), "prohibited", |field, value, _| {
        if is_empty(value) { Ok(()) } else { Err(fail("prohibited", field)) }
    })
    .on_missing()
}

/// Must be missing or empty when `other` equals `value`.
pub fn prohibited_if(other: Column, value: impl Into<Value>) -> Rule {
    let value = value.into();
    let shown = value.to_string();
    Rule::with_message(format!("prohibited_if({}, {shown})", other.name), "prohibited_if", move |field, v, record| {
        if record.get(other) == Some(&value) && !is_empty(v) {
            Err(fail("prohibited_if", field)
                .with("other", other.name)
                .with("value", value.clone()))
        } else {
            Ok(())
        }
    })
    .on_missing()
    .reads(other)
}

/// Must be missing or empty unless `other` equals `value`.
pub fn prohibited_unless(other: Column, value: impl Into<Value>) -> Rule {
    let value = value.into();
    let shown = value.to_string();
    Rule::with_message(
        format!("prohibited_unless({}, {shown})", other.name),
        "prohibited_unless",
        move |field, v, record| {
            if record.get(other) != Some(&value) && !is_empty(v) {
                Err(fail("prohibited_unless", field)
                    .with("other", other.name)
                    .with("value", value.clone()))
            } else {
                Ok(())
            }
        },
    )
    .on_missing()
    .reads(other)
}

const YES: [&str; 4] = ["yes", "on", "1", "true"];
const NO: [&str; 4] = ["no", "off", "0", "false"];

fn one_of(value: &Value, words: [&str; 4], flag: bool) -> bool {
    match value {
        Value::Bool(b) => *b == flag,
        Value::Number(n) => n.as_i64() == Some(i64::from(flag)),
        Value::String(s) => words.contains(&s.as_str()),
        _ => false,
    }
}

/// Must be sent and be `true`, `1`, `"yes"`, `"on"`, `"1"` or `"true"` (terms of service).
pub fn accepted() -> Rule {
    Rule::with_message("accepted".into(), "accepted", |field, value, _| {
        if one_of(value, YES, true) { Ok(()) } else { Err(fail("accepted", field)) }
    })
    .on_missing()
    .documented([RuleDoc::Required])
}

/// Must be sent and be `false`, `0`, `"no"`, `"off"`, `"0"` or `"false"`.
pub fn declined() -> Rule {
    Rule::with_message("declined".into(), "declined", |field, value, _| {
        if one_of(value, NO, false) { Ok(()) } else { Err(fail("declined", field)) }
    })
    .on_missing()
    .documented([RuleDoc::Required])
}

/// The body must also carry `<field>_confirmation` with the same value:
/// `.field(PASSWORD, [required(), min(8), confirmed()])` wants `password_confirmation`.
/// That key is let through `fillable` (and `reject_unknown`) for validation only; it is never
/// written or given to hooks.
pub fn confirmed() -> Rule {
    Rule::with_message("confirmed".into(), "confirmed", |field, value, record| {
        let key = format!("{field}_confirmation");
        if record.get_named(&key) == Some(value) { Ok(()) } else { Err(fail("confirmed", field)) }
    })
    .confirms()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnType;
    use serde_json::json;

    const A: Column = Column::new("t", "a", ColumnType::Text);
    const B: Column = Column::new("t", "b", ColumnType::Text);
    const C: Column = Column::new("t", "c", ColumnType::Text);

    fn ok(rule: &Rule, record: &Record) -> bool {
        rule.run("a", record.get(A), record).is_ok()
    }

    fn rec(pairs: &[(Column, Value)]) -> Record {
        let mut r = Record::new();
        for (c, v) in pairs {
            r.set(*c, v.clone());
        }
        r
    }

    #[test]
    fn conditional_required() {
        let empty = rec(&[]);
        let b_x = rec(&[(B, json!("x"))]);
        let a_and_b = rec(&[(A, json!(1)), (B, json!("x"))]);
        assert!(!ok(&required_if(B, "x"), &b_x) && ok(&required_if(B, "x"), &empty));
        assert!(ok(&required_if(B, "x"), &a_and_b));
        assert!(!ok(&required_unless(B, "y"), &b_x) && ok(&required_unless(B, "x"), &b_x));
        assert!(!ok(&required_with([B, C]), &b_x) && ok(&required_with([B, C]), &empty));
        assert!(ok(&required_with_all([B, C]), &b_x));
        assert!(!ok(&required_with_all([B, C]), &rec(&[(B, json!("x")), (C, json!("y"))])));
        assert!(!ok(&required_without([B, C]), &b_x) && ok(&required_without([B]), &b_x));
        assert!(!ok(&required_without_all([B, C]), &empty) && ok(&required_without_all([B, C]), &b_x));
    }

    #[test]
    fn presence() {
        let missing = rec(&[]);
        let null = rec(&[(A, Value::Null)]);
        let blank = rec(&[(A, json!(" "))]);
        assert!(!ok(&present(), &missing) && ok(&present(), &null));
        assert!(ok(&filled(), &missing) && !ok(&filled(), &null) && !ok(&filled(), &blank));
        assert!(ok(&prohibited(), &missing) && !ok(&prohibited(), &rec(&[(A, json!("x"))])));
        let b_x = rec(&[(A, json!(1)), (B, json!("x"))]);
        assert!(!ok(&prohibited_if(B, "x"), &b_x) && ok(&prohibited_unless(B, "x"), &b_x));
    }

    #[test]
    fn accepted_and_declined() {
        for yes in [json!(true), json!(1), json!("yes"), json!("on")] {
            assert!(ok(&accepted(), &rec(&[(A, yes.clone())])), "{yes}");
            assert!(!ok(&declined(), &rec(&[(A, yes)])));
        }
        assert!(!ok(&accepted(), &rec(&[])), "must be sent");
        assert!(ok(&declined(), &rec(&[(A, json!("off"))])));
    }

    #[test]
    fn confirmation() {
        let mut r = rec(&[(A, json!("secret"))]);
        assert!(!ok(&confirmed(), &r));
        r.set_extra("a_confirmation", "secret");
        assert!(ok(&confirmed(), &r));
        r.set_extra("a_confirmation", "other");
        assert!(!ok(&confirmed(), &r));
    }
}
