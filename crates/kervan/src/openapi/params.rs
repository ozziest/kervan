//! Parameters: path parameters typed by the column they are matched against, the query
//! features the endpoint opened (with exactly what each allows), and `Accept-Language`.

use serde_json::{Value, json};

use super::filter;
use super::input;
use super::registry::Components;
use crate::context::EndpointInfo;
use crate::i18n::Languages;
use crate::include::Include;
use crate::parents::Parent;
use crate::query::{FieldsRule, Order, PerPage, QueryRules};
use crate::schema::{Column, Table};

/// `{id}` is the primary key, `{user_id}` the parent's key; unknown names (custom routes) are
/// strings.
pub(crate) fn path(path: &str, info: Option<&EndpointInfo>, parents: &[Parent]) -> Vec<Value> {
    path.split('/')
        .filter_map(|s| s.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
        .map(|name| {
            let column = info
                .filter(|i| i.id_param == name)
                .map(|i| i.table.primary_key)
                .or_else(|| {
                    parents
                        .iter()
                        .find(|p| p.param == Some(name))
                        .map(|p| p.key)
                });
            let schema = column.map_or_else(|| json!({ "type": "string" }), input::value);
            json!({ "name": name, "in": "path", "required": true, "schema": schema })
        })
        .collect()
}

/// `Accept-Language`, when the app speaks more than one language.
pub(crate) fn language(languages: &Languages) -> Option<Value> {
    if languages.supported.len() < 2 {
        return None;
    }
    Some(json!({
        "name": "Accept-Language",
        "in": "header",
        "required": false,
        "description": format!(
            "The language of messages, from: {} (default {}). Sent back as `Content-Language`.",
            languages.supported.join(", "),
            languages.default
        ),
        "schema": { "type": "string" },
    }))
}

/// How the endpoint pages: `None` for endpoints without pages.
pub(crate) enum Pages {
    None,
    /// Fixed size; `per_page` is refused.
    Fixed(u64),
    Choice(PerPage),
    /// `cursor_paginate`: `per_page` (unless fixed), `after`, `before`, `last`.
    Cursor(PerPage),
}

/// The query parameters of a read endpoint. `name` prefixes the `q` schema's component name.
pub(crate) fn query(
    components: &mut Components,
    name: &str,
    table: &'static Table,
    rules: &QueryRules,
    pages: Pages,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut add = |name: &str, description: String, schema: Value| {
        out.push(
            json!({ "name": name, "in": "query", "required": false, "description": description, "schema": schema }),
        );
    };
    match pages {
        Pages::None | Pages::Cursor(_) => {}
        Pages::Fixed(size) => add(
            "page",
            format!("Page number, from 1; anything else is page 1. {size} rows per page."),
            json!({ "type": "integer", "minimum": 1, "default": 1 }),
        ),
        Pages::Choice(per_page) => {
            add(
                "page",
                "Page number, from 1; anything else is page 1.".into(),
                json!({ "type": "integer", "minimum": 1, "default": 1 }),
            );
            add(
                "per_page",
                format!("Rows per page, {} to {}.", per_page.min, per_page.max),
                json!({ "type": "integer", "minimum": per_page.min, "maximum": per_page.max, "default": per_page.default }),
            );
        }
    }
    if let Pages::Cursor(per_page) = pages {
        if per_page.min != per_page.max {
            add(
                "per_page",
                format!("Rows per page, {} to {}.", per_page.min, per_page.max),
                json!({ "type": "integer", "minimum": per_page.min, "maximum": per_page.max, "default": per_page.default }),
            );
        }
        let cursor = json!({ "type": "string", "minLength": 1 });
        add(
            "after",
            "The page after this cursor: send `pagination.next` of the previous answer.".into(),
            cursor.clone(),
        );
        add("before", "The page before this cursor: send `pagination.previous` of the previous answer.".into(), cursor);
        add(
            "last",
            "`true`: the last page. Send at most one of `after`, `before` and `last`.".into(),
            json!({ "type": "boolean", "default": false }),
        );
    }
    let columns = match &rules.fields {
        FieldsRule::List(list) => Some(list.clone()),
        FieldsRule::Any => Some(table.columns.to_vec()),
        FieldsRule::Closed => None,
    };
    if let Some(columns) = columns {
        add("fields", "Comma-separated columns to return; `*` alone: every column.".into(), fields(&columns));
    }
    if !rules.sort_by.is_empty() {
        add("sort", sort_description(rules, table), sort(&rules.sort_by));
    }
    if let Some(filters) = &rules.filters {
        let reference = components.add_with(&format!("{name}.filter"), |me| filter::schema(filters, me));
        out.push(json!({
            "name": "q", "in": "query", "required": false,
            "description": filter::description(filters),
            "content": { "application/json": { "schema": reference } },
        }));
    }
    if !rules.includes.is_empty() {
        let (description, schema) = with(&rules.includes);
        out.push(
            json!({ "name": "with", "in": "query", "required": false, "description": description, "schema": schema }),
        );
    }
    if rules.with_trashed {
        out.push(json!({
            "name": "trashed", "in": "query", "required": false,
            "description": "`true`, `1`, `on` or `yes` (any case): soft-deleted rows are included.",
            "schema": { "type": "boolean", "default": false },
        }));
    }
    for param in &mut out {
        if param["schema"]["type"] == "array" {
            param["style"] = json!("form");
            param["explode"] = json!(false);
        }
    }
    out
}

/// A comma-separated list of these values.
fn list(values: Vec<Value>, unique: bool) -> Value {
    let mut schema = json!({ "type": "array", "items": { "type": "string", "enum": values } });
    if unique {
        schema["uniqueItems"] = json!(true);
    }
    schema
}

/// The allowed columns, or `*` alone.
fn fields(columns: &[Column]) -> Value {
    let mut values: Vec<Value> = names(columns).into_iter().map(Value::from).collect();
    values.push(Value::from("*"));
    let mut schema = list(values, false);
    schema["if"] = json!({ "contains": { "const": "*" } });
    schema["then"] = json!({ "maxItems": 1 });
    schema
}

/// `name`, `-name` or `+name` per allowed column, each column at most once (`name,-name` is a
/// 400 too).
fn sort(columns: &[Column]) -> Value {
    let forms = |c: &Column| {
        vec![Value::from(c.name), Value::from(format!("-{}", c.name)), Value::from(format!("+{}", c.name))]
    };
    let values: Vec<Value> = columns.iter().flat_map(forms).collect();
    let once: Vec<Value> = columns
        .iter()
        .map(|c| json!({ "contains": { "enum": forms(c) }, "minContains": 0, "maxContains": 1 }))
        .collect();
    let mut schema = list(values, false);
    schema["allOf"] = Value::Array(once);
    schema
}

/// `-created_at,title` for a default sort; `None` when there is none.
pub(crate) fn order_text(order: &[(Column, Order)]) -> Option<String> {
    if order.is_empty() {
        return None;
    }
    let order: Vec<String> = order
        .iter()
        .map(|(c, o)| match o {
            Order::Asc => c.name.to_string(),
            Order::Desc => format!("-{}", c.name),
        })
        .collect();
    Some(order.join(","))
}

fn sort_description(rules: &QueryRules, table: &Table) -> String {
    let default = order_text(&rules.default_sort).unwrap_or_else(|| "the primary key".to_string());
    format!(
        "Comma-separated; `-` descending, `+` or nothing ascending, each column once. Default: {default}. \
         Ties are ordered by {}.",
        table.primary_key.name
    )
}

/// `?with=`: a list of names when no include takes fields or children, otherwise the
/// `name{field,child{..}}` form as a pattern built from the include tree (the tree is finite,
/// so the pattern is exact; only "each relation once" is left to the description).
fn with(includes: &[Include]) -> (String, Value) {
    let flat = includes
        .iter()
        .all(|i| i.fields.is_none() && i.children.is_empty());
    let names: Vec<Value> = includes.iter().map(|i| Value::from(i.name())).collect();
    if flat {
        return ("Comma-separated related rows to add, each once.".into(), list(names, true));
    }
    let tree = includes
        .iter()
        .map(describe_include)
        .collect::<Vec<_>>()
        .join("; ");
    (
        format!(
            "Related rows to add: `name`, or `name{{field,child{{..}}}}` to pick fields and nested \
             relations (`,` or `|` between items, each relation once). Allowed: {tree}."
        ),
        json!({ "type": "string", "pattern": format!("^{}$", items_pattern(includes, &[])) }),
    )
}

/// Separators around and between items, as `include::parse_with` reads them.
fn items_pattern(includes: &[Include], fields: &[Column]) -> String {
    let mut alternatives: Vec<String> = includes.iter().map(item_pattern).collect();
    alternatives.extend(fields.iter().map(|c| c.name.to_string()));
    if alternatives.is_empty() {
        return "[ ,|]*".to_string();
    }
    let item = format!("(?:{})", alternatives.join("|"));
    format!("[ ,|]*(?:{item}(?:[ ,|]+{item})*)?[ ,|]*")
}

/// `author`, or `author{..}` with its allowed fields and children inside.
fn item_pattern(include: &Include) -> String {
    let fields = include.fields.as_deref().unwrap_or(&[]);
    format!("{}(?:\\{{{}\\}})?", include.name(), items_pattern(&include.children, fields))
}

/// `author (fields: id, name; with: role (..))`
fn describe_include(include: &Include) -> String {
    let mut parts = Vec::new();
    if let Some(fields) = &include.fields {
        parts.push(format!("fields: {}", names(fields).join(", ")));
    }
    if !include.children.is_empty() {
        parts.push(format!(
            "with: {}",
            include
                .children
                .iter()
                .map(describe_include)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if parts.is_empty() { include.name().to_string() } else { format!("{} ({})", include.name(), parts.join("; ")) }
}

fn names(columns: &[Column]) -> Vec<&'static str> {
    columns.iter().map(|c| c.name).collect()
}
