//! The shape of a row in a response: the table's columns minus the view's hidden ones, plus the
//! includes the endpoint opened. Every column is promised (`required`) only when nothing can
//! take one away: no `?fields=`, no view or app map, no hook on the finished rows.

use serde_json::{Map, Value, json};

use super::registry::Components;
use super::schema;
use crate::include::Include;
use crate::schema::{Column, RelationKind, Table};
use crate::view::{Presenter, RecordMap, View};

pub(crate) struct RowShape<'a> {
    pub table: &'static Table,
    pub view: Option<&'a View>,
    pub app_maps: &'a [RecordMap],
    /// The client may pick columns (`?fields=`, or an include's `.fields(..)`).
    pub picked: bool,
    /// A hook runs on the finished rows.
    pub hooks: bool,
    pub includes: &'a [Include],
}

impl<'a> RowShape<'a> {
    /// A row as `view` shows it, outside an endpoint (custom route documents).
    pub(crate) fn view(view: &'a View) -> Self {
        RowShape { table: view.table, view: Some(view), app_maps: &[], picked: false, hooks: false, includes: &[] }
    }

    pub(crate) fn of(table: &'static Table, presenter: &'a Presenter) -> Self {
        RowShape {
            table,
            view: presenter.view.as_ref(),
            app_maps: &presenter.app_maps,
            picked: false,
            hooks: false,
            includes: &[],
        }
    }
}

/// Registers the row (and its includes) and returns its `$ref`.
pub(crate) fn row(components: &mut Components, shape: &RowShape<'_>) -> Value {
    let hidden: &[Column] = shape.view.map(|v| v.hidden.as_slice()).unwrap_or(&[]);
    let maps: Vec<&RecordMap> = shape
        .view
        .into_iter()
        .flat_map(|v| v.maps.iter())
        .chain(shape.app_maps)
        .collect();
    let columns: Vec<&Column> = shape
        .table
        .columns
        .iter()
        .filter(|c| !hidden.contains(c))
        .filter(|c| !shape.view.is_some_and(|v| v.secrets.contains(c)))
        .collect();
    let open = !maps.is_empty() || shape.hooks;
    let partial = shape.picked || open;

    let mut properties = Map::new();
    for column in &columns {
        properties.insert(column.name.to_string(), schema::output(column));
    }
    // Fields a map adds, as `View::document_field` says.
    for field in shape.view.into_iter().flat_map(|v| v.documented.iter()) {
        let column = Column { table: shape.table.name, name: field.name, ty: field.ty, nullable: field.nullable };
        let mut value = schema::output(&column);
        value["description"] = Value::from("Added by a view map.");
        properties.insert(field.name.to_string(), value);
    }
    for include in shape.includes {
        let child = RowShape {
            table: include.view.table,
            view: Some(include.presenter.view.as_ref().unwrap_or(&include.view)),
            app_maps: &include.presenter.app_maps,
            picked: include.fields.is_some(),
            hooks: shape.hooks,
            includes: &include.children,
        };
        let mut reference = row(components, &child);
        if !include.pivot.is_empty()
            && let Some(mut related) = components.get(&reference).cloned()
        {
            // The link's own columns (`.pivot([..])`), next to the related row's.
            let mut columns = Map::new();
            for column in &include.pivot {
                columns.insert(column.name.to_string(), schema::output(column));
            }
            let required: Vec<&str> = include.pivot.iter().map(|c| c.name).collect();
            let pivot_table = include.relation.pivot.map_or("", |p| p.table());
            related["properties"]["pivot"] = json!({
                "type": "object",
                "description": format!("Columns of the link row in `{pivot_table}`."),
                "properties": columns,
                "required": required,
                "additionalProperties": false,
            });
            if let Some(list) = related.get_mut("required").and_then(Value::as_array_mut) {
                list.push(json!("pivot"));
            }
            let name = reference["$ref"]
                .as_str()
                .and_then(|r| r.rsplit('/').next())
                .unwrap_or("row")
                .to_string();
            reference = components.add(&format!("{name}.with_{pivot_table}"), related);
        }
        let mut value = match include.relation.kind {
            RelationKind::HasOne => json!({ "anyOf": [reference, { "type": "null" }] }),
            RelationKind::HasMany | RelationKind::Through => json!({ "type": "array", "items": reference }),
        };
        value["description"] = Value::from(format!("Only when `with` asks for `{}`.", include.name()));
        properties.insert(include.name().to_string(), value);
    }

    let mut s = json!({ "type": "object", "properties": properties });
    if !partial {
        s["required"] = json!(columns.iter().map(|c| c.name).collect::<Vec<_>>());
    }
    if !open {
        // Nothing but Kervan writes the row, and Kervan writes only these keys.
        s["additionalProperties"] = json!(false);
    }
    components.add(&name(shape, hidden, &maps, partial), s)
}

/// `users.without_email.add_display_name.with_posts.partial`
fn name(shape: &RowShape<'_>, hidden: &[Column], maps: &[&RecordMap], partial: bool) -> String {
    let mut name = shape.table.name.to_string();
    if !hidden.is_empty() {
        name.push_str(".without_");
        name.push_str(&hidden.iter().map(|c| c.name).collect::<Vec<_>>().join("_"));
    }
    for map in maps {
        name.push('.');
        name.push_str(short_name(map.name()));
    }
    for include in shape.includes {
        name.push_str(".with_");
        name.push_str(include.name());
    }
    if partial {
        name.push_str(".partial");
    }
    name
}

/// `golden::views::add_display_name` → `add_display_name`; closures keep their function's name.
fn short_name(path: &str) -> &str {
    let path = path.split('<').next().unwrap_or(path);
    path.rsplit("::")
        .find(|segment| !segment.is_empty() && !segment.contains('{'))
        .unwrap_or("map")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        assert_eq!(short_name("golden::views::add_display_name"), "add_display_name");
        assert_eq!(short_name("my_api::views::public::{{closure}}"), "public");
        assert_eq!(short_name("f<u8>"), "f");
    }
}
