//! The OpenAPI document, built from the same tables, rules and list settings the handlers use,
//! and the router: each route is added together with its documentation.

use axum::Router;
use axum::handler::Handler;
use axum::routing::{MethodFilter, on};
use serde_json::{Map, Value, json};

use super::query::ListRules;
use super::validation::{Rule, Rules};
use crate::schema::{Column, ColumnType, Table};

fn column_schema(column: &Column) -> Value {
    let mut schema = match column.ty {
        ColumnType::BigInt => json!({ "type": "integer", "format": "int64" }),
        ColumnType::Integer => json!({ "type": "integer", "format": "int32" }),
        ColumnType::Varchar(max) => json!({ "type": "string", "maxLength": max }),
        ColumnType::Text => json!({ "type": "string" }),
        ColumnType::Boolean => json!({ "type": "boolean" }),
        ColumnType::Timestamp => json!({ "type": "string", "format": "date-time" }),
    };
    if column.nullable {
        schema["nullable"] = json!(true);
    }
    schema
}

/// A row as the response shows it: hidden columns left out, added values documented.
pub fn record(table: &Table, hide: &[&str], extra: Value) -> Value {
    let shown: Vec<&Column> = table
        .columns
        .iter()
        .filter(|c| !hide.contains(&c.name))
        .collect();
    let mut properties: Map<String, Value> = shown
        .iter()
        .map(|c| (c.name.to_string(), column_schema(c)))
        .collect();
    if let Value::Object(extra) = extra {
        properties.extend(extra);
    }
    json!({ "type": "object", "properties": properties, "required": shown.iter().map(|c| c.name).collect::<Vec<_>>() })
}

/// A request body: the fillable columns, with what the rules add.
pub fn body(table: &Table, fillable: &[&str], rules: &Rules, strict: bool, patch: bool) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for name in fillable {
        let column = table
            .column(name)
            .expect("fillable columns are in the table");
        let mut prop = column_schema(column);
        let text = matches!(column.ty, ColumnType::Varchar(_) | ColumnType::Text);
        let (min, max) = if text { ("minLength", "maxLength") } else { ("minimum", "maximum") };
        for rule in rules.iter().filter(|(f, _)| f == name).flat_map(|(_, r)| r) {
            match *rule {
                Rule::Required if !patch => required.push(*name),
                Rule::Email => prop["format"] = json!("email"),
                Rule::Min(n) => prop[min] = json!(n),
                Rule::Max(n) => prop[max] = json!(n),
                Rule::Between(low, high) => (prop[min], prop[max]) = (json!(low), json!(high)),
                _ => {}
            }
        }
        properties.insert(name.to_string(), prop);
    }
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": !strict })
}

pub fn page(item: Value) -> Value {
    let int = json!({ "type": "integer" });
    let pagination: Map<String, Value> = ["total", "lastPage", "perPage", "currentPage", "from", "to"]
        .iter()
        .map(|k| (k.to_string(), int.clone()))
        .collect();
    json!({ "type": "object", "properties": {
        "data": { "type": "array", "items": item },
        "pagination": { "type": "object", "properties": pagination },
    } })
}

fn description(status: u16) -> &'static str {
    match status {
        200 => "OK.",
        201 => "Created.",
        204 => "Done.",
        400 => "The request is not valid.",
        401 => "The admin token is missing or wrong.",
        404 => "The item is not found.",
        413 => "The body is too large.",
        429 => "Too many requests.",
        503 => "The search engine is unavailable.",
        _ => "Internal server error.",
    }
}

#[derive(Default)]
pub struct RouteDoc<'a> {
    pub summary: &'static str,
    pub tag: &'static str,
    pub params: &'static [&'static str],
    pub list: Option<&'a ListRules>,
    pub text: bool,
    pub with: &'static [&'static str],
    pub body: Option<Value>,
    pub ok: (u16, Option<Value>),
    pub also: Option<u16>,
    pub errors: &'static [u16],
    pub admin: bool,
    /// A custom route: it reads no query or body, so it documents no 400.
    pub custom: bool,
}

fn operation(doc: RouteDoc<'_>) -> Value {
    let mut params: Vec<Value> = doc
        .params
        .iter()
        .map(|p| json!({ "name": p, "in": "path", "required": true, "schema": { "type": "integer" } }))
        .collect();
    params.push(json!({ "name": "Accept-Language", "in": "header", "schema": { "type": "string", "example": "tr" } }));
    let query = |name: &str, schema: Value| json!({ "name": name, "in": "query", "schema": schema });
    if let Some(list) = doc.list {
        if let Some(p) = list.per_page {
            params.push(query("page", json!({ "type": "integer", "minimum": 1 })));
            params.push(query("per_page", json!({ "type": "integer", "minimum": p.min, "maximum": p.max })));
        }
        if let Some(fields) = list.fields {
            params.push(query(
                "fields",
                json!({ "type": "string", "description": format!("Any of: {}", fields.join(", ")) }),
            ));
        }
        if let Some(sortable) = list.sortable {
            let text = format!("Any of: {}; - for descending", sortable.join(", "));
            params.push(query("sort", json!({ "type": "string", "description": text })));
        }
        if !list.filters.is_empty() {
            params.push(query("q", json!({ "type": "string", "description": "A JSON filter." })));
        }
    }
    let with: Vec<&str> = match doc.list {
        Some(list) if doc.with.is_empty() => list.includes.iter().map(|i| i.relation.name).collect(),
        _ => doc.with.to_vec(),
    };
    if !with.is_empty() {
        params.push(query("with", json!({ "type": "string", "description": format!("Any of: {}", with.join(", ")) })));
    }
    if doc.text {
        params.push(query("text", json!({ "type": "string", "maxLength": 200 })));
    }
    let content = |schema: &Value| json!({ "application/json": { "schema": schema } });
    let mut responses = Map::new();
    let (status, schema) = &doc.ok;
    for code in std::iter::once(*status).chain(doc.also) {
        let mut response = json!({ "description": description(code) });
        if let Some(schema) = schema {
            response["content"] = content(schema);
        }
        responses.insert(code.to_string(), response);
    }
    let error = json!({ "type": "object", "properties": { "error": { "type": "string" } }, "required": ["error"] });
    let validation = json!({ "type": "object", "properties": {
        "errors": { "type": "object", "additionalProperties": { "type": "array", "items": { "type": "string" } } },
    } });
    let mut errors = if doc.custom { vec![500] } else { vec![400, 500] };
    errors.extend(doc.errors);
    if doc.admin {
        errors.push(401);
    }
    if doc.body.is_some() {
        errors.push(413);
    }
    errors.sort_unstable();
    for code in errors {
        let schema = if code == 400 && doc.body.is_some() { &validation } else { &error };
        responses.insert(code.to_string(), json!({ "description": description(code), "content": content(schema) }));
    }
    let mut op = json!({ "summary": doc.summary, "tags": [doc.tag], "parameters": params, "responses": responses });
    if let Some(body) = &doc.body {
        op["requestBody"] = json!({ "required": true, "content": content(body) });
    }
    if doc.admin {
        op["security"] = json!([{ "adminToken": [] }]);
    }
    op
}

/// The router and the document, built together: a route cannot be served undocumented.
pub struct Api<S> {
    pub router: Router<S>,
    pub paths: Map<String, Value>,
}

impl<S: Clone + Send + Sync + 'static> Api<S> {
    pub fn new() -> Self {
        Self { router: Router::new(), paths: Map::new() }
    }

    pub fn add<H, T>(&mut self, method: &str, path: &str, handler: H, doc: RouteDoc<'_>)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let filter = match method {
            "get" => MethodFilter::GET,
            "post" => MethodFilter::POST,
            "put" => MethodFilter::PUT,
            "patch" => MethodFilter::PATCH,
            _ => MethodFilter::DELETE,
        };
        self.router = std::mem::take(&mut self.router).route(path, on(filter, handler));
        let entry = self
            .paths
            .entry(format!("/api{path}"))
            .or_insert_with(|| json!({}));
        entry[method] = operation(doc);
    }

    pub fn document(&self, title: &str, version: &str) -> Value {
        json!({
            "openapi": "3.0.3",
            "info": { "title": title, "version": version },
            "paths": self.paths,
            "components": { "securitySchemes": {
                "adminToken": { "type": "http", "scheme": "bearer", "description": "The server's ADMIN_TOKEN." },
            } },
        })
    }
}

/// The Scalar API reference for the document at `url`.
pub fn docs_page(url: &str) -> String {
    format!(
        r#"<!doctype html>
<html>
  <head><title>API reference</title><meta charset="utf-8" /></head>
  <body>
    <script id="api-reference" data-url="{url}"></script>
    <script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
  </body>
</html>"#
    )
}
