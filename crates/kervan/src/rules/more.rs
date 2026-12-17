//! More built-in rules: formats, sets and comparisons.

use serde_json::Value;

use super::Rule;
use super::doc::RuleDoc;
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::Column;
use crate::value::parse_timestamp;

fn fail(key: &'static str, field: &str) -> Message {
    Message::new(key).with("field", field)
}

fn text_rule(name: String, key: &'static str, ok: impl Fn(&str) -> bool + Send + Sync + 'static) -> Rule {
    Rule::with_message(name, key, move |field, value, _| match value.as_str() {
        Some(s) if ok(s) => Ok(()),
        _ => Err(fail(key, field)),
    })
}

/// Says `null` is fine. Every rule but `required` already skips `null`; the column type check
/// still refuses `null` on a `NOT NULL` column.
pub fn nullable() -> Rule {
    Rule::with_message("nullable".into(), "nullable", |_, _, _| Ok(()))
}

/// `YYYY-MM-DD`, or an RFC 3339 timestamp.
pub fn date() -> Rule {
    text_rule("date".into(), "date", |s| {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() || parse_timestamp(s).is_some()
    })
    .documented([RuleDoc::Date])
}

/// The value must not be one of `refused`.
pub fn not_in<V: Into<Value>>(refused: impl IntoIterator<Item = V>) -> Rule {
    let refused: Vec<Value> = refused.into_iter().map(Into::into).collect();
    let name = format!(
        "not_in({})",
        refused
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let doc = RuleDoc::NoneOf(refused.clone());
    Rule::with_message(
        name,
        "not_in",
        move |field, value, _| {
            if refused.contains(value) { Err(fail("not_in", field)) } else { Ok(()) }
        },
    )
    .documented([doc])
}

/// The string must match `pattern` (Rust `regex` syntax; matching takes linear time, so no
/// input can make it slow). A pattern that does not compile is `KERVAN-E004` at startup.
pub fn regex(pattern: &str) -> Rule {
    let name = format!("regex({pattern:?})");
    match ::regex::Regex::new(pattern) {
        Ok(re) => text_rule(name, "regex", move |s| re.is_match(s)).documented([RuleDoc::Pattern(pattern.to_string())]),
        Err(e) => Rule::with_message(name, "regex", |field, _, _| Err(fail("regex", field)))
            .with_problem(format!("the pattern does not compile: {e}")),
    }
}

/// An `http://` or `https://` URL with a host and no spaces.
pub fn url() -> Rule {
    text_rule("url".into(), "url", |s| {
        let rest = s
            .strip_prefix("https://")
            .or_else(|| s.strip_prefix("http://"));
        rest.is_some_and(|rest| {
            let host = rest.split(['/', '?', '#']).next().unwrap_or("");
            !host.is_empty() && !s.chars().any(char::is_whitespace)
        })
    })
    .documented([RuleDoc::Format("uri"), RuleDoc::Pattern(r"^https?://[^\s/?#]\S*$".to_string())])
}

/// A UUID string (for text columns; a `Uuid` column checks this by its type already).
pub fn uuid() -> Rule {
    text_rule("uuid".into(), "uuid", |s| ::uuid::Uuid::parse_str(s).is_ok()).documented([RuleDoc::Format("uuid")])
}

/// The value equals the value of `other` in the same record: `same(users::PASSWORD)`.
pub fn same(other: Column) -> Rule {
    Rule::with_message(format!("same({})", other.name), "same", move |field, value, record: &Record| {
        if record.get(other) == Some(value) { Ok(()) } else { Err(fail("same", field).with("other", other.name)) }
    })
    .reads(other)
}

/// The value differs from the value of `other` in the same record.
pub fn different(other: Column) -> Rule {
    Rule::with_message(format!("different({})", other.name), "different", move |field, value, record: &Record| {
        if record.get(other) == Some(value) { Err(fail("different", field).with("other", other.name)) } else { Ok(()) }
    })
    .reads(other)
}

/// ASCII letters only.
pub fn alpha() -> Rule {
    text_rule("alpha".into(), "alpha", |s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphabetic()))
        .documented([RuleDoc::Pattern("^[A-Za-z]+$".to_string())])
}

/// ASCII letters and digits only.
pub fn alpha_num() -> Rule {
    text_rule("alpha_num".into(), "alpha_num", |s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .documented([RuleDoc::Pattern("^[A-Za-z0-9]+$".to_string())])
}

/// ASCII letters, digits, `-` and `_` only.
pub fn alpha_dash() -> Rule {
    text_rule("alpha_dash".into(), "alpha_dash", |s| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
    .documented([RuleDoc::Pattern("^[A-Za-z0-9_-]+$".to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnType;
    use serde_json::json;

    const A: Column = Column::new("t", "a", ColumnType::Text);
    const B: Column = Column::new("t", "b", ColumnType::Text);

    fn passes(rule: &Rule, value: Value) -> bool {
        rule.run("a", Some(&value), &Record::new().with(A, value.clone()).with(B, "x"))
            .is_ok()
    }

    #[test]
    fn formats() {
        assert!(passes(&date(), json!("2026-12-02")) && passes(&date(), json!("2026-12-02T10:00:00Z")));
        assert!(!passes(&date(), json!("02.12.2026")) && !passes(&date(), json!(20261202)));
        assert!(passes(&url(), json!("https://example.com/a?b")) && !passes(&url(), json!("ftp://x")));
        assert!(!passes(&url(), json!("https:// x")) && !passes(&url(), json!("https://")));
        assert!(passes(&uuid(), json!("67e55044-10b1-426f-9247-bb680e5fe0c8")) && !passes(&uuid(), json!("nope")));
        assert!(passes(&alpha(), json!("Ada")) && !passes(&alpha(), json!("Ada1")));
        assert!(passes(&alpha_num(), json!("Ada1")) && !passes(&alpha_num(), json!("Ada-1")));
        assert!(passes(&alpha_dash(), json!("ada-1_x")) && !passes(&alpha_dash(), json!("ada 1")));
    }

    #[test]
    fn regex_compiles_or_reports() {
        assert!(passes(&regex("^[a-z]+$"), json!("ada")) && !passes(&regex("^[a-z]+$"), json!("Ada")));
        assert!(
            regex("(")
                .problem()
                .is_some_and(|p| p.starts_with("the pattern does not compile"))
        );
    }

    #[test]
    fn sets_and_comparisons() {
        assert!(passes(&not_in(["root"]), json!("ada")) && !passes(&not_in(["root"]), json!("root")));
        assert!(passes(&same(B), json!("x")) && !passes(&same(B), json!("y")));
        assert!(passes(&different(B), json!("y")) && !passes(&different(B), json!("x")));
        assert_eq!(same(B).columns(), [B]);
    }
}
