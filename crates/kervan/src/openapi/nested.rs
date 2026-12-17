//! `insert().nested(..)`: the body keys of the related rows, and the same keys in the response.

use serde_json::{Map, Value, json};

use super::input;
use super::operation::Op;
use super::registry::Components;
use super::row::{RowShape, row as row_ref};
use crate::endpoints::Nested;
use crate::schema::RelationKind;

/// The body schemas of the relations, and the created row's schema with the written relations
/// added (a new component; the row alone stays as it was).
pub(crate) fn document(
    op: &mut Op<'_>,
    components: &mut Components,
    list: &[Nested],
    row: Value,
) -> (Map<String, Value>, Value) {
    let mut body = Map::new();
    if list.is_empty() {
        return (body, row);
    }
    let mut out = Map::new();
    for nested in list {
        let name = nested.name();
        let table = nested.view.table;
        let what = match (nested.kind, nested.relation.pivot) {
            (RelationKind::Through, Some(pivot)) => {
                format!("links existing `{}` rows (one `{}` row each)", table.name, pivot.table())
            }
            _ => match (nested.create.is_some(), nested.link) {
                (true, true) => format!("creates a `{}` row, or links an existing one", table.name),
                (true, false) => format!("creates `{}` rows", table.name),
                _ => format!("links an existing `{}` row", table.name),
            },
        };
        op.line(format!(
            "`{name}` {what} in the same transaction; any error leaves nothing written. The response has them under `{name}`."
        ));
        let key = input::value(nested.relation.remote);
        let max = nested.max_items.unwrap_or(0);
        let mut schema = match nested.kind {
            RelationKind::HasOne => {
                let mut options = Vec::new();
                if let Some(created) = created(nested) {
                    options.push(created);
                }
                if nested.link {
                    let id = nested.relation.remote.name;
                    options.push(json!({
                        "type": "object",
                        "properties": { id: key },
                        "required": [id],
                        "additionalProperties": false,
                        "description": format!("An existing `{}` the client may see.", table.name),
                    }));
                }
                if options.len() == 1 { options.remove(0) } else { json!({ "anyOf": options }) }
            }
            RelationKind::HasMany => {
                json!({ "type": "array", "items": created(nested).unwrap_or(json!({})), "maxItems": max })
            }
            RelationKind::Through => json!({
                "type": "array",
                "items": key,
                "maxItems": max,
                "description": format!("Keys of existing `{}` rows the client may see.", table.name),
            }),
        };
        if nested.kind == RelationKind::HasOne {
            input::describe(&mut schema, &format!("Sets `{}`; do not send both.", nested.relation.local.name));
        }
        body.insert(name.to_string(), schema);

        let child = row_ref(components, &RowShape::of(table, &nested.presenter));
        let value = match nested.kind {
            RelationKind::HasOne => child,
            _ => json!({ "type": "array", "items": child }),
        };
        out.insert(
            name.to_string(),
            json!({ "allOf": [value], "description": format!("Only when the body sends `{name}`.") }),
        );
    }

    let Some(mut shape) = components.get(&row).cloned() else { return (body, row) };
    let Some(properties) = shape.get_mut("properties").and_then(Value::as_object_mut) else { return (body, row) };
    properties.extend(out);
    let base = row["$ref"]
        .as_str()
        .and_then(|r| r.rsplit('/').next())
        .unwrap_or("row")
        .to_string();
    let names: Vec<&str> = list.iter().map(Nested::name).collect();
    let row = components.add(&format!("{base}.nested_{}", names.join("_")), shape);
    (body, row)
}

/// A row to create: the `.create([..])` columns, typed and narrowed by the rules.
fn created(nested: &Nested) -> Option<Value> {
    let columns = nested.create.as_ref()?;
    let mut properties = Map::new();
    for column in columns {
        let rules = nested.rules.as_ref().map(|r| r.of(*column)).unwrap_or(&[]);
        properties.insert(column.name.to_string(), input::field(*column, rules));
    }
    let mut schema = json!({ "type": "object", "properties": properties, "additionalProperties": false });
    let required: Vec<&str> = nested
        .rules
        .as_ref()
        .map(|r| r.required_columns().iter().map(|c| c.name).collect())
        .unwrap_or_default();
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    Some(schema)
}
