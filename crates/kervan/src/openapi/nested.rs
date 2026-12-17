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
pub(crate) fn document<S>(
    op: &mut Op<'_>,
    components: &mut Components,
    list: &[Nested<S>],
    on_update: bool,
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
            _ => match (nested.creates(), nested.link) {
                (true, true) => format!("creates a `{}` row, or links an existing one", table.name),
                (true, false) => format!("creates `{}` rows", table.name),
                _ => format!("links an existing `{}` row", table.name),
            },
        };
        let sent = nested.key_in_body();
        op.line(format!(
            "`{sent}` {what} in the same transaction; any error leaves nothing written. The response has them under `{name}`."
        ));
        if on_update {
            use crate::endpoints::nested::Change;
            let sent = nested.key_in_body();
            match nested.change {
                Some(Change::Replace) => op.line(format!("`{sent}` replaces the stored ones; not sent, they stay.")),
                Some(Change::Append) => op.line(format!("`{sent}` is added to the stored ones.")),
                Some(Change::Sync) => op.line(format!(
                    "`{sent}`: an item with its `{}` updates that stored row, one without is added, and a stored row left out is removed.",
                    nested.view.table.primary_key.name
                )),
                None => {}
            }
        }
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
                let mut item = created(nested).unwrap_or(json!({}));
                let pk = nested.view.table.primary_key;
                if on_update
                    && nested.change == Some(crate::endpoints::nested::Change::Sync)
                    && let Some(properties) = item.get_mut("properties").and_then(Value::as_object_mut)
                {
                    let mut key = input::value(pk);
                    input::describe(&mut key, "A stored row of this item to update; leave out to add a row.");
                    properties.insert(pk.name.to_string(), key);
                }
                json!({ "type": "array", "items": item, "maxItems": max })
            }
            RelationKind::Through => json!({
                "type": "array",
                "items": key,
                "maxItems": max,
                "description": format!("Keys of existing `{}` rows the client may see.", table.name),
            }),
        };
        if let Some(own) = &nested.input {
            // `.input(hook)`: the app's own shape, from its type.
            schema = (own.schema)();
            if nested.kind != RelationKind::HasOne && schema["type"] == "array" {
                schema["maxItems"] = json!(max);
            }
            let note = match nested.kind {
                RelationKind::Through => format!("At most {max} keys."),
                RelationKind::HasMany => format!("At most {max} rows."),
                RelationKind::HasOne => String::new(),
            };
            if !note.is_empty() && schema.is_object() {
                input::describe(&mut schema, &note);
            }
        }
        if nested.kind == RelationKind::HasOne && schema.is_object() {
            input::describe(&mut schema, &format!("Sets `{}`; do not send both.", nested.relation.local.name));
        }
        body.insert(nested.key_in_body().to_string(), schema);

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
fn created<S>(nested: &Nested<S>) -> Option<Value> {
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
