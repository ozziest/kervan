//! The `?q=` JSON as a schema (`query::parse_filter`): an object of conditions, or an array of
//! groups, each key `[$or.|$and.]<field>[.$op]` and only for the fields and operators the
//! endpoint allowed. The value's schema follows the operator.

use serde_json::{Map, Value, json};

use super::input;
use crate::query::{Filters, MAX_CONDITIONS, MAX_DEPTH, MAX_IN_VALUES, Op};
use crate::schema::Column;

/// The schema; `me` is its own `$ref` (groups nest).
pub(crate) fn schema(filters: &Filters, me: &Value) -> Value {
    let mut keys = Map::new();
    for (column, ops) in &filters.columns {
        add_field(&mut keys, column.name, *column, ops);
    }
    for (relation, column, ops) in &filters.related {
        add_field(&mut keys, &format!("{}.{}", relation.name, column.name), *column, ops);
    }
    json!({
        "oneOf": [
            { "type": "object", "minProperties": 1, "patternProperties": keys, "additionalProperties": false },
            { "type": "array", "minItems": 1, "items": me },
        ],
    })
}

/// The `q` parameter's description.
pub(crate) fn description(filters: &Filters) -> String {
    format!(
        "JSON filter. Allowed: {}. An object joins its keys with AND (`$or.` prefix: OR); an array \
         holds groups, joined by the first key's prefix. AND and OR may not be mixed on one level. \
         Like operators take `*` as the wildcard. At most {MAX_DEPTH} levels and {MAX_CONDITIONS} \
         conditions.",
        filters.describe()
    )
}

/// One pattern per key: `name`, `name.$not`, `name.$gt`, ..., each with an optional `$or.` or
/// `$and.` prefix.
fn add_field(keys: &mut Map<String, Value>, field: &str, column: Column, ops: &[Op]) {
    let mut by_suffix: Vec<(&'static str, Vec<Value>)> = Vec::new();
    for op in ops {
        let suffix = op.suffix();
        let value = value_schema(column, *op);
        match by_suffix.iter_mut().find(|(s, _)| *s == suffix) {
            Some((_, values)) => values.push(value),
            None => by_suffix.push((suffix, vec![value])),
        }
    }
    for (suffix, mut values) in by_suffix {
        let key = if suffix.is_empty() { field.to_string() } else { format!("{field}.{suffix}") };
        let value = if values.len() == 1 { values.remove(0) } else { json!({ "anyOf": values }) };
        keys.insert(format!("^(\\$(or|and)\\.)?{}$", escape(&key)), value);
    }
}

/// What the operator takes: `null` for the null checks, text for likes, a list for `in`, two
/// values for `between`, otherwise one value of the column (never `null`).
fn value_schema(column: Column, op: Op) -> Value {
    let one = input::value(column);
    match op {
        Op::Null | Op::NotNull => json!({ "type": "null" }),
        op if op.is_like() => json!({ "type": "string" }),
        Op::In | Op::NotIn => json!({ "type": "array", "items": one, "minItems": 1, "maxItems": MAX_IN_VALUES }),
        Op::Between | Op::NotBetween => json!({ "type": "array", "items": one, "minItems": 2, "maxItems": 2 }),
        _ => one,
    }
}

/// Field names are letters, digits, `_` and `.`; suffixes add `$`.
fn escape(key: &str) -> String {
    key.chars()
        .flat_map(|c| match c {
            '.' | '$' => vec!['\\', c],
            c => vec![c],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::Ops;
    use crate::schema::{ColumnType, Relation};

    const AGE: Column = Column::new("users", "age", ColumnType::Integer).nullable();
    const USER_ID: Column = Column::new("posts", "user_id", ColumnType::BigInt);
    const NAME: Column = Column::new("users", "name", ColumnType::Text);
    const AUTHOR: Relation = Relation::has_one("author", USER_ID, Column::new("users", "id", ColumnType::BigInt));

    #[test]
    fn keys_follow_the_allowed_operators() {
        let mut filters = Filters::new();
        filters.column(AGE, [Op::Eq, Op::Null, Op::In, Op::Between]);
        filters.related(AUTHOR, NAME, Ops::TEXT);
        let me = json!({ "$ref": "#/components/schemas/q" });
        let s = schema(&filters, &me);
        let keys = &s["oneOf"][0]["patternProperties"];
        assert_eq!(
            keys["^(\\$(or|and)\\.)?age$"],
            json!({ "anyOf": [{ "type": "integer", "format": "int32" }, { "type": "null" }] })
        );
        assert_eq!(keys["^(\\$(or|and)\\.)?age\\.\\$in$"]["maxItems"], MAX_IN_VALUES);
        assert_eq!(keys["^(\\$(or|and)\\.)?age\\.\\$between$"]["minItems"], 2);
        assert_eq!(keys["^(\\$(or|and)\\.)?author\\.name\\.\\$like$"], json!({ "type": "string" }));
        assert!(keys.get("^(\\$(or|and)\\.)?age\\.\\$gt$").is_none(), "not allowed, not listed");
        assert_eq!(s["oneOf"][1]["items"], me);
    }
}
