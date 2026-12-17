//! What the server accepts for one column: its type (`value::to_typed`) narrowed by the column's
//! rules. Each built-in rule's check becomes the JSON Schema keywords that accept exactly the
//! same values, for every JSON type the column takes (`min(3)` is `minLength` on a string and
//! `minimum` on a number). Rules skip `null`; the column's `NOT NULL` and `required()` do not.

use serde_json::{Map, Value, json};

use crate::rules::Rule;
use crate::rules::doc::{JsonType, RuleDoc};
use crate::schema::{Column, ColumnType};

/// A body field: the column type plus its rules. Names every rule in the description, so
/// `custom`, `same` and `different` (no schema form) are still listed.
pub(crate) fn field(column: Column, rules: &[Rule]) -> Value {
    let mut schema = build(column, rules);
    if !rules.is_empty() {
        let names: Vec<&str> = rules.iter().map(Rule::name).collect();
        describe(&mut schema, &format!("Rules: {}.", names.join(", ")));
    }
    schema
}

/// A value of the column that is never `null`: path parameters and filter values.
pub(crate) fn value(column: Column) -> Value {
    build(Column { nullable: false, ..column }, &[])
}

/// Appends a sentence to the schema's description.
pub(crate) fn describe(schema: &mut Value, text: &str) {
    let joined = match schema.get("description").and_then(Value::as_str) {
        Some(existing) => format!("{existing} {text}"),
        None => text.to_string(),
    };
    schema["description"] = Value::from(joined);
}

fn build(column: Column, rules: &[Rule]) -> Value {
    let docs: Vec<&RuleDoc> = rules.iter().flat_map(Rule::docs).collect();
    let required = docs.contains(&&RuleDoc::Required);
    let null_ok = column.nullable && !required;

    let mut s = Map::new();
    // `None`: any JSON type (a JSON column).
    let mut types: Option<Vec<&'static str>> = match column.ty {
        ColumnType::Integer | ColumnType::BigInt => Some(vec!["integer"]),
        ColumnType::Real => Some(vec!["number"]),
        ColumnType::Boolean => Some(vec!["boolean"]),
        ColumnType::Text
        | ColumnType::Varchar(_)
        | ColumnType::Timestamp
        | ColumnType::Date
        | ColumnType::Time
        | ColumnType::Uuid
        | ColumnType::Enum(_) => Some(vec!["string"]),
        // A decimal string, or a JSON number.
        ColumnType::Numeric => Some(vec!["string", "number"]),
        ColumnType::Json => None,
        ColumnType::Blob => Some(Vec::new()),
    };
    match column.ty {
        ColumnType::Integer => put(&mut s, "format", "int32"),
        ColumnType::BigInt => put(&mut s, "format", "int64"),
        ColumnType::Varchar(n) => put(&mut s, "maxLength", n),
        ColumnType::Timestamp => put(&mut s, "format", "date-time"),
        ColumnType::Date => {
            put(&mut s, "format", "date");
            put(&mut s, "description", "Years 1000 to 9999.");
        }
        ColumnType::Time => put(&mut s, "pattern", super::schema::TIME_INPUT),
        ColumnType::Uuid => put(&mut s, "format", "uuid"),
        ColumnType::Numeric => put(&mut s, "format", "decimal"),
        ColumnType::Blob => put(&mut s, "description", "Binary columns are not accepted in a request."),
        _ => {}
    }

    for doc in &docs {
        match doc {
            RuleDoc::Type(t) => narrow(&mut types, *t),
            doc if doc.needs_string() => narrow(&mut types, JsonType::String),
            _ => {}
        }
    }

    let mut not_in: Vec<Value> = Vec::new();
    match &types {
        Some(list) if list.is_empty() => {
            // Nothing but `null` gets through `to_typed` (binary columns).
            let schema = if null_ok { json!({ "type": "null" }) } else { json!({ "not": {} }) };
            return merge(schema, s);
        }
        Some(list) => {
            let mut names: Vec<Value> = list.iter().map(|t| Value::from(*t)).collect();
            if null_ok {
                names.push(Value::from("null"));
            }
            s.insert("type".into(), if names.len() == 1 { names.remove(0) } else { Value::Array(names) });
        }
        None if !null_ok => not_in.push(Value::Null),
        None => {}
    }

    let kinds = Kinds::of(types.as_deref());
    let mut all_of: Vec<Value> = Vec::new();
    // An enum column starts the list; an `in_list` rule narrows it.
    let mut one_of: Option<Vec<Value>> = column
        .ty
        .enum_values()
        .map(|values| values.iter().map(|v| Value::from(*v)).collect());
    for doc in &docs {
        match doc {
            RuleDoc::Required => {
                // Not blank, not empty (`null` is handled by the type above).
                if kinds.string {
                    raise(&mut s, "minLength", 1);
                }
                if kinds.array {
                    raise(&mut s, "minItems", 1);
                }
            }
            RuleDoc::Min(n) => {
                if kinds.string && *n > 0 {
                    raise(&mut s, "minLength", *n);
                }
                if kinds.number {
                    raise(&mut s, "minimum", *n);
                }
                if kinds.array && *n > 0 {
                    raise(&mut s, "minItems", *n);
                }
            }
            RuleDoc::Max(n) => {
                if kinds.string {
                    lower(&mut s, "maxLength", (*n).max(0));
                }
                if kinds.number {
                    lower(&mut s, "maximum", *n);
                }
                if kinds.array {
                    lower(&mut s, "maxItems", (*n).max(0));
                }
            }
            RuleDoc::Format(format) => match s.get("format") {
                Some(existing) if existing != *format => all_of.push(json!({ "format": format })),
                _ => put(&mut s, "format", *format),
            },
            RuleDoc::Date => all_of.push(json!({ "anyOf": [{ "format": "date" }, { "format": "date-time" }] })),
            RuleDoc::Pattern(pattern) => match s.get("pattern") {
                Some(_) => all_of.push(json!({ "pattern": pattern })),
                None => put(&mut s, "pattern", pattern.as_str()),
            },
            RuleDoc::OneOf(values) => {
                one_of = Some(match one_of.take() {
                    Some(known) => known.into_iter().filter(|v| values.contains(v)).collect(),
                    None => values.clone(),
                });
            }
            RuleDoc::NoneOf(values) => not_in.extend(values.iter().cloned()),
            RuleDoc::UniqueItems => {
                if kinds.array {
                    put(&mut s, "uniqueItems", true);
                }
            }
            RuleDoc::Type(_) => {}
        }
    }
    if let Some(mut values) = one_of {
        // Rules skip `null`, so a nullable column still takes it.
        if null_ok && !values.contains(&Value::Null) {
            values.push(Value::Null);
        }
        s.insert("enum".into(), Value::Array(values));
    }
    if !not_in.is_empty() {
        s.insert("not".into(), json!({ "enum": not_in }));
    }
    if !all_of.is_empty() {
        s.insert("allOf".into(), Value::Array(all_of));
    }
    Value::Object(s)
}

/// Which JSON types the value may have, for keywords that depend on it.
struct Kinds {
    string: bool,
    number: bool,
    array: bool,
}

impl Kinds {
    fn of(types: Option<&[&'static str]>) -> Self {
        match types {
            None => Kinds { string: true, number: true, array: true },
            Some(list) => Kinds {
                string: list.contains(&"string"),
                number: list.contains(&"number") || list.contains(&"integer"),
                array: false,
            },
        }
    }
}

/// Keeps the types the rule allows. A rule that allows none of them (a contradiction in the
/// rules) changes nothing: every request fails there anyway.
fn narrow(types: &mut Option<Vec<&'static str>>, to: JsonType) {
    let to = to.as_str();
    match types {
        None => *types = Some(vec![to]),
        Some(list) => {
            let kept: Vec<&'static str> = list
                .iter()
                .filter_map(|t| match (*t, to) {
                    (a, b) if a == b => Some(to),
                    ("number", "integer") => Some("integer"),
                    _ => None,
                })
                .collect();
            if !kept.is_empty() {
                *list = kept;
            }
        }
    }
}

fn put(s: &mut Map<String, Value>, key: &str, value: impl Into<Value>) {
    s.insert(key.to_string(), value.into());
}

/// Sets a lower bound, keeping the stricter one.
fn raise(s: &mut Map<String, Value>, key: &str, n: i64) {
    let current = s.get(key).and_then(Value::as_i64);
    if current.is_none_or(|c| n > c) {
        put(s, key, n);
    }
}

/// Sets an upper bound, keeping the stricter one.
fn lower(s: &mut Map<String, Value>, key: &str, n: i64) {
    let current = s.get(key).and_then(Value::as_i64);
    if current.is_none_or(|c| n < c) {
        put(s, key, n);
    }
}

fn merge(schema: Value, extra: Map<String, Value>) -> Value {
    let mut out = schema;
    if let Some(description) = extra.get("description").and_then(Value::as_str) {
        describe(&mut out, description);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{alpha, between, date, email, in_list, integer, max, min, not_in, regex, required, string, url};

    const NAME: Column = Column::new("users", "name", ColumnType::Varchar(50));
    const BIO: Column = Column::new("users", "bio", ColumnType::Text).nullable();
    const AGE: Column = Column::new("users", "age", ColumnType::Integer).nullable();
    const DATA: Column = Column::new("users", "data", ColumnType::Json);
    const PRICE: Column = Column::new("items", "price", ColumnType::Numeric);
    const FILE: Column = Column::new("files", "data", ColumnType::Blob).nullable();

    #[test]
    fn types_without_rules() {
        assert_eq!(field(NAME, &[]), json!({ "type": "string", "maxLength": 50 }));
        assert_eq!(field(AGE, &[]), json!({ "type": ["integer", "null"], "format": "int32" }));
        assert_eq!(field(DATA, &[]), json!({ "not": { "enum": [null] } }), "NOT NULL json: anything but null");
        assert_eq!(field(PRICE, &[])["type"], json!(["string", "number"]));
        assert_eq!(field(FILE, &[])["type"], "null", "binary is never read from a request");
        assert_eq!(value(AGE)["type"], "integer", "path and filter values are never null");
    }

    #[test]
    fn rules_become_keywords_for_the_column_type() {
        let name = field(NAME, &[required(), min(3), max(80)]);
        assert_eq!(name["minLength"], 3);
        assert_eq!(name["maxLength"], 50, "the stricter bound wins");
        assert_eq!(name["description"], "Rules: required, min(3), max(80).");

        let age = field(AGE, &[required(), between(18, 99)]);
        assert_eq!((&age["type"], &age["minimum"], &age["maximum"]), (&json!("integer"), &json!(18), &json!(99)));

        let bio = field(BIO, &[email(), alpha(), regex("^a")]);
        assert_eq!((&bio["format"], &bio["pattern"]), (&json!("email"), &json!("^[A-Za-z]+$")));
        assert_eq!(bio["allOf"], json!([{ "pattern": "^a" }]));
        assert_eq!(bio["type"], json!(["string", "null"]), "rules skip null");

        let role = field(BIO, &[in_list(["admin", "user"]), not_in(["root"])]);
        assert_eq!(role["enum"], json!(["admin", "user", null]));
        assert_eq!(role["not"], json!({ "enum": ["root"] }));
    }

    #[test]
    fn rules_narrow_untyped_columns() {
        let data = field(DATA, &[string(), min(2)]);
        assert_eq!((&data["type"], &data["minLength"]), (&json!("string"), &json!(2)));
        let any = field(DATA, &[min(2)]);
        assert_eq!((&any["minLength"], &any["minimum"], &any["minItems"]), (&json!(2), &json!(2), &json!(2)));
        assert_eq!(field(PRICE, &[integer()])["type"], "integer");
        let link = field(DATA, &[url(), date()]);
        assert_eq!((&link["type"], &link["format"]), (&json!("string"), &json!("uri")));
        assert_eq!(link["allOf"][0]["anyOf"][1], json!({ "format": "date-time" }));
    }
}
