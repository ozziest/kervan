//! Rules about the shape of a value: string formats, digits, sizes, arrays.

use std::cmp::Ordering;

use serde_json::Value;

use super::Rule;
use super::builtin::{Kind, measure};
use super::doc::{JsonType, RuleDoc};
use crate::i18n::Message;

fn fail(key: &'static str, field: &str) -> Message {
    Message::new(key).with("field", field)
}

fn text_rule(name: String, key: &'static str, ok: impl Fn(&str) -> bool + Send + Sync + 'static) -> Rule {
    Rule::with_message(name, key, move |field, value, _| match value.as_str() {
        Some(s) if ok(s) => Ok(()),
        _ => Err(fail(key, field)),
    })
}

/// Strings: exactly `n` characters. Numbers: exactly `n`. Arrays: exactly `n` items.
pub fn size(n: i64) -> Rule {
    Rule::with_message(format!("size({n})"), "size", move |field, value, _| match measure(value, n) {
        Some((_, Ordering::Equal)) => Ok(()),
        Some((Kind::Chars, _)) => Err(fail("size.chars", field).with("n", n)),
        Some((Kind::Number, _)) => Err(fail("size.number", field).with("n", n)),
        Some((Kind::Items, _)) => Err(fail("size.items", field).with("n", n)),
        None => Ok(()),
    })
    .documented([RuleDoc::Min(n), RuleDoc::Max(n)])
}

/// The digits of a non-negative integer, or of a string of digits; `None` for anything else.
fn digit_count(value: &Value) -> Option<usize> {
    match value {
        Value::Number(n) => n.as_u64().map(|u| u.to_string().len()),
        Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => Some(s.len()),
        _ => None,
    }
}

/// Only digits (a non-negative integer, or a string of digits), exactly `n` of them. A string
/// keeps leading zeros: `digits(5)` accepts `"01234"`.
pub fn digits(n: usize) -> Rule {
    Rule::with_message(format!("digits({n})"), "digits", move |field, value, _| {
        if digit_count(value) == Some(n) { Ok(()) } else { Err(fail("digits", field).with("n", n)) }
    })
}

/// Only digits, between `low` and `high` of them.
pub fn digits_between(low: usize, high: usize) -> Rule {
    let mut rule =
        Rule::with_message(format!("digits_between({low}, {high})"), "digits_between", move |field, value, _| {
            match digit_count(value) {
                Some(count) if (low..=high).contains(&count) => Ok(()),
                _ => Err(fail("digits_between", field)
                    .with("low", low)
                    .with("high", high)),
            }
        });
    if low > high {
        rule = rule.with_problem(format!("low ({low}) is greater than high ({high})"));
    }
    rule
}

/// A number (or numeric string) with between `low` and `high` digits after the point:
/// `decimal(2, 2)` for prices like `9.90`. A JSON number loses trailing zeros (`9.90` arrives
/// as `9.9`), so send money as a string when the places matter.
pub fn decimal(low: usize, high: usize) -> Rule {
    let mut rule = Rule::with_message(format!("decimal({low}, {high})"), "decimal", move |field, value, _| {
        let text = match value {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            _ => String::new(),
        };
        let places = text.parse::<rust_decimal::Decimal>().ok().map(|_| {
            text.split_once('.')
                .map_or(0, |(_, fraction)| fraction.len())
        });
        match places {
            Some(p) if (low..=high).contains(&p) => Ok(()),
            _ => Err(fail("decimal", field).with("low", low).with("high", high)),
        }
    });
    if low > high {
        rule = rule.with_problem(format!("low ({low}) is greater than high ({high})"));
    }
    rule
}

/// An integer that `n` divides: `multiple_of(5)`. `0` is refused at startup.
pub fn multiple_of(n: i64) -> Rule {
    let rule =
        Rule::with_message(format!("multiple_of({n})"), "multiple_of", move |field, value, _| match value.as_i64() {
            Some(v) if n != 0 && v % n == 0 => Ok(()),
            _ => Err(fail("multiple_of", field).with("n", n)),
        });
    if n == 0 { rule.with_problem("multiple_of(0) accepts nothing".to_string()) } else { rule }
}

/// A JSON array.
pub fn array() -> Rule {
    Rule::with_message(
        "array".into(),
        "array",
        |field, value, _| {
            if value.is_array() { Ok(()) } else { Err(fail("array", field)) }
        },
    )
    .documented([RuleDoc::Type(JsonType::Array)])
}

/// An array whose items are all different.
pub fn distinct() -> Rule {
    Rule::with_message("distinct".into(), "distinct", |field, value, _| match value.as_array() {
        Some(items) => {
            let unique = items
                .iter()
                .enumerate()
                .all(|(i, item)| !items[..i].contains(item));
            if unique { Ok(()) } else { Err(fail("distinct", field)) }
        }
        None => Ok(()),
    })
    .documented([RuleDoc::UniqueItems])
}

/// Hexadecimal digits only (`0-9`, `a-f`, `A-F`).
pub fn hex() -> Rule {
    text_rule("hex".into(), "hex", |s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .documented([RuleDoc::Pattern("^[0-9A-Fa-f]+$".to_string())])
}

/// ASCII characters only.
pub fn ascii() -> Rule {
    text_rule("ascii".into(), "ascii", |s| s.is_ascii()).documented([RuleDoc::Pattern("^[\\x00-\\x7F]*$".to_string())])
}

/// No upper-case letters.
pub fn lowercase() -> Rule {
    text_rule("lowercase".into(), "lowercase", |s| s.to_lowercase() == s)
}

/// No lower-case letters.
pub fn uppercase() -> Rule {
    text_rule("uppercase".into(), "uppercase", |s| s.to_uppercase() == s)
}

/// An IPv4 or IPv6 address.
pub fn ip() -> Rule {
    text_rule("ip".into(), "ip", |s| s.parse::<std::net::IpAddr>().is_ok())
}

/// An IPv4 address (`192.168.0.1`).
pub fn ipv4() -> Rule {
    text_rule("ipv4".into(), "ipv4", |s| s.parse::<std::net::Ipv4Addr>().is_ok()).documented([RuleDoc::Format("ipv4")])
}

/// An IPv6 address (`::1`).
pub fn ipv6() -> Rule {
    text_rule("ipv6".into(), "ipv6", |s| s.parse::<std::net::Ipv6Addr>().is_ok()).documented([RuleDoc::Format("ipv6")])
}

/// A MAC address: six pairs of hex digits split by `:` or `-` (`00:1A:2B:3C:4D:5E`).
pub fn mac_address() -> Rule {
    text_rule("mac_address".into(), "mac_address", |s| {
        let sep = if s.contains('-') { '-' } else { ':' };
        let parts: Vec<&str> = s.split(sep).collect();
        parts.len() == 6
            && parts
                .iter()
                .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    })
    .documented([RuleDoc::Pattern("^[0-9A-Fa-f]{2}([:-])(?:[0-9A-Fa-f]{2}\\1){4}[0-9A-Fa-f]{2}$".to_string())])
}

/// A string that is valid JSON text (`"{\"a\":1}"`).
pub fn json() -> Rule {
    text_rule("json".into(), "json", |s| serde_json::from_str::<Value>(s).is_ok())
}

/// A ULID: 26 Crockford base32 characters, the first one `0`-`7`.
pub fn ulid() -> Rule {
    const ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZabcdefghjkmnpqrstvwxyz";
    text_rule("ulid".into(), "ulid", |s| {
        s.len() == 26
            && s.starts_with(['0', '1', '2', '3', '4', '5', '6', '7'])
            && s.chars().all(|c| ALPHABET.contains(c))
    })
    .documented([RuleDoc::Pattern("^[0-7][0-9A-HJKMNP-TV-Za-hjkmnp-tv-z]{25}$".to_string())])
}

fn list(values: &[&'static str]) -> String {
    values.join(", ")
}

/// Starts with one of `prefixes`.
pub fn starts_with(prefixes: impl IntoIterator<Item = &'static str>) -> Rule {
    let prefixes: Vec<&'static str> = prefixes.into_iter().collect();
    let shown = list(&prefixes);
    Rule::with_message(format!("starts_with({shown})"), "starts_with", move |field, value, _| match value.as_str() {
        Some(s) if prefixes.iter().any(|p| s.starts_with(p)) => Ok(()),
        _ => Err(fail("starts_with", field).with("values", prefixes.clone())),
    })
}

/// Ends with one of `suffixes`.
pub fn ends_with(suffixes: impl IntoIterator<Item = &'static str>) -> Rule {
    let suffixes: Vec<&'static str> = suffixes.into_iter().collect();
    let shown = list(&suffixes);
    Rule::with_message(format!("ends_with({shown})"), "ends_with", move |field, value, _| match value.as_str() {
        Some(s) if suffixes.iter().any(|p| s.ends_with(p)) => Ok(()),
        _ => Err(fail("ends_with", field).with("values", suffixes.clone())),
    })
}

/// Contains none of `parts` (case-sensitive): `doesnt_contain(["<", ">"])`.
pub fn doesnt_contain(parts: impl IntoIterator<Item = &'static str>) -> Rule {
    let parts: Vec<&'static str> = parts.into_iter().collect();
    let shown = list(&parts);
    Rule::with_message(format!("doesnt_contain({shown})"), "doesnt_contain", move |field, value, _| {
        match value.as_str() {
            Some(s) if parts.iter().any(|p| s.contains(p)) => {
                Err(fail("doesnt_contain", field).with("values", parts.clone()))
            }
            _ => Ok(()),
        }
    })
}

/// A date or time in this `chrono` format: `date_format("%d.%m.%Y")`. A format with an unknown
/// `%` item is `KERVAN-E004` at startup.
pub fn date_format(format: &'static str) -> Rule {
    use chrono::format::{Item, StrftimeItems};
    let parses = move |s: &str| {
        chrono::NaiveDateTime::parse_from_str(s, format).is_ok()
            || chrono::NaiveDate::parse_from_str(s, format).is_ok()
            || chrono::NaiveTime::parse_from_str(s, format).is_ok()
            || chrono::DateTime::parse_from_str(s, format).is_ok()
    };
    let rule =
        Rule::with_message(format!("date_format({format:?})"), "date_format", move |field, value, _| {
            match value.as_str() {
                Some(s) if parses(s) => Ok(()),
                _ => Err(fail("date_format", field).with("format", format)),
            }
        });
    let broken = StrftimeItems::new(format).any(|item| matches!(item, Item::Error));
    if broken { rule.with_problem(format!("{format:?} is not a valid chrono format")) } else { rule }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Record;
    use serde_json::json;

    fn passes(rule: &Rule, value: Value) -> bool {
        rule.run("a", Some(&value), &Record::new()).is_ok()
    }

    #[test]
    fn sizes_and_digits() {
        assert!(passes(&size(3), json!("abc")) && !passes(&size(3), json!("ab")));
        assert!(passes(&size(2), json!([1, 2])) && passes(&size(5), json!(5)) && !passes(&size(5), json!(6)));
        assert!(passes(&digits(5), json!("01234")) && passes(&digits(3), json!(123)));
        assert!(!passes(&digits(3), json!(-12)) && !passes(&digits(3), json!("12a")));
        assert!(passes(&digits_between(2, 4), json!(123)) && !passes(&digits_between(2, 4), json!(12345)));
        assert!(digits_between(3, 2).problem().is_some());
        assert!(passes(&decimal(2, 2), json!("9.90")) && !passes(&decimal(2, 2), json!(9.9)));
        assert!(passes(&decimal(0, 2), json!(10)) && !passes(&decimal(0, 2), json!("x")));
        assert!(passes(&multiple_of(5), json!(15)) && !passes(&multiple_of(5), json!(7)));
        assert!(multiple_of(0).problem().is_some());
    }

    #[test]
    fn arrays() {
        assert!(passes(&array(), json!([])) && !passes(&array(), json!("x")));
        assert!(passes(&distinct(), json!([1, 2])) && !passes(&distinct(), json!([1, 1])));
    }

    #[test]
    fn formats() {
        assert!(passes(&hex(), json!("0aF")) && !passes(&hex(), json!("0x1")));
        assert!(passes(&ascii(), json!("abc")) && !passes(&ascii(), json!("çay")));
        assert!(passes(&lowercase(), json!("çay 1")) && !passes(&lowercase(), json!("Çay")));
        assert!(passes(&uppercase(), json!("ÇAY")) && !passes(&uppercase(), json!("Çay")));
        assert!(passes(&ip(), json!("::1")) && passes(&ipv4(), json!("10.0.0.1")) && !passes(&ipv4(), json!("::1")));
        assert!(passes(&ipv6(), json!("fe80::1")) && !passes(&ip(), json!("999.0.0.1")));
        assert!(
            passes(&mac_address(), json!("00:1A:2B:3C:4D:5E")) && passes(&mac_address(), json!("00-1a-2b-3c-4d-5e"))
        );
        assert!(
            !passes(&mac_address(), json!("00:1A:2B:3C:4D")) && !passes(&mac_address(), json!("00:1A-2B:3C:4D:5E"))
        );
        assert!(passes(&json(), json!("{\"a\":1}")) && !passes(&json(), json!("{a}")));
        assert!(
            passes(&ulid(), json!("01ARZ3NDEKTSV4RRFFQ69G5FAV"))
                && !passes(&ulid(), json!("81ARZ3NDEKTSV4RRFFQ69G5FAV"))
        );
        assert!(
            passes(&starts_with(["https://"]), json!("https://x")) && !passes(&starts_with(["a", "b"]), json!("c"))
        );
        assert!(passes(&ends_with([".png", ".jpg"]), json!("a.jpg")) && !passes(&ends_with([".png"]), json!("a.gif")));
        assert!(passes(&doesnt_contain(["<"]), json!("ok")) && !passes(&doesnt_contain(["<"]), json!("<b>")));
    }

    #[test]
    fn date_formats() {
        assert!(
            passes(&date_format("%d.%m.%Y"), json!("09.12.2026"))
                && !passes(&date_format("%d.%m.%Y"), json!("2026-12-09"))
        );
        assert!(passes(&date_format("%H:%M"), json!("22:05")));
        assert!(date_format("%Q").problem().is_some());
    }
}
