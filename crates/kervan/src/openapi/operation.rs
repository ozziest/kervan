//! One route → one OpenAPI operation. What the handler does that a client can see is written
//! here from the endpoint's config; hooks and middlewares are the project's own code and are
//! not described.

use serde_json::{Value, json};

use super::custom;
use super::middleware;
use super::params;
use super::reads;
use super::registry::Components;
use super::responses::Errors;
use super::row::{self, RowShape};
use super::writes;
use crate::app::Route;
use crate::context::EndpointInfo;
use crate::endpoints::EndpointDef;
use crate::parents::Parent;

/// What the per-kind builders fill in.
pub(crate) struct Op<'a> {
    pub value: Value,
    /// `posts.insert`: prefixes component names of this operation's own shapes.
    pub name: String,
    pub info: &'a EndpointInfo,
    pub parents: &'a [Parent],
    pub lines: Vec<String>,
}

impl Op<'_> {
    pub(crate) fn respond(&mut self, status: &str, response: Value) {
        self.value["responses"][status] = response;
    }

    pub(crate) fn params(&mut self, params: Vec<Value>) {
        if let Some(list) = self.value["parameters"].as_array_mut() {
            list.extend(params);
        }
    }

    pub(crate) fn line(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    /// 404 for an item route; a nested route already says "or a parent item".
    pub(crate) fn not_found(&mut self, errors: &Errors) {
        if self.value["responses"].get("404").is_none() {
            self.respond("404", errors.error("The item is not found."));
        }
    }
}

pub(crate) fn operation<S: 'static>(
    components: &mut Components,
    errors: &Errors,
    route: &Route<S>,
    operation_id: String,
) -> Value {
    let mut value = json!({
        "operationId": operation_id,
        "parameters": params::path(&route.path, route.info.as_ref(), route.endpoint.parents()),
        "responses": {},
    });
    if !route.resource.is_empty() {
        value["tags"] = json!([route.resource]);
    }
    if let Some(language) = params::language(&route.languages)
        && let Some(list) = value["parameters"].as_array_mut()
    {
        list.push(language);
    }
    let mut value = match (&route.endpoint, &route.info) {
        (EndpointDef::Custom(custom), _) => custom::operation(value, components, errors, custom),
        (_, Some(info)) => built_in(value, components, errors, route, info),
        (_, None) => value,
    };
    middleware::apply(&mut value, &route.middleware.documentation(), errors);
    value
}

fn built_in<S: 'static>(
    value: Value,
    components: &mut Components,
    errors: &Errors,
    route: &Route<S>,
    info: &EndpointInfo,
) -> Value {
    let name = super::document::operation_id(route);
    let parents = route.endpoint.parents();
    let mut op = Op { value, name, info, parents, lines: Vec::new() };
    if !parents.is_empty() {
        op.line(parents_line(parents));
        op.respond("404", errors.error("The item, or a parent item, is not found."));
    }
    // Deletes return no rows: nothing to register.
    let row = if route.endpoint.presenter().is_some() { row_of(components, route, info) } else { Value::Null };
    let row = policy(&mut op, errors, route, info, row);
    match &route.endpoint {
        EndpointDef::Insert(e) => writes::insert(&mut op, components, errors, e, row),
        EndpointDef::Upsert(e) => writes::upsert(&mut op, components, errors, e, row),
        EndpointDef::Update(e) => writes::update(&mut op, components, errors, e, row),
        EndpointDef::Patch(e) => writes::patch(&mut op, components, errors, e, row),
        EndpointDef::BulkInsert(e) => super::bulk::insert(&mut op, components, errors, e, row),
        EndpointDef::BulkPatch(e) => super::bulk::patch(&mut op, components, errors, e, row),
        EndpointDef::BulkDelete(e) => super::bulk::delete(&mut op, components, errors, &e.limit),
        EndpointDef::BulkForceDelete(e) => super::bulk::delete(&mut op, components, errors, &e.limit),
        EndpointDef::PatchWhere(e) => super::bulk::patch_where(&mut op, components, errors, e, row),
        EndpointDef::DeleteWhere(e) => super::bulk::delete_where(&mut op, components, errors, e),
        EndpointDef::Delete(_) => writes::delete(&mut op, errors, false),
        EndpointDef::ForceDelete(_) => writes::delete(&mut op, errors, true),
        EndpointDef::Paginate(e) => reads::paginate(&mut op, components, errors, e, row),
        EndpointDef::CursorPaginate(e) => reads::cursor_paginate(&mut op, components, errors, e, row),
        EndpointDef::Search(e) => reads::search(&mut op, components, errors, e, row),
        EndpointDef::ListAll(e) => reads::list_all(&mut op, components, errors, e, row),
        EndpointDef::Show(e) => reads::show(&mut op, components, errors, e, row),
        EndpointDef::Link(e) => writes::link(&mut op, components, errors, e),
        EndpointDef::Custom(_) => {}
    }
    super::version::apply(&mut op, errors);
    op.respond("500", errors.error("Internal server error (details are only in the server log)."));
    let mut value = op.value;
    value["summary"] = json!(summary(info));
    if !op.lines.is_empty() {
        value["description"] = json!(op.lines.join("\n\n"));
    }
    value
}

/// `Api::policy`: a write the table's policy guards may answer 403; `.can(..)` adds `_can` to
/// each row.
fn policy<S: 'static>(op: &mut Op<'_>, errors: &Errors, route: &Route<S>, info: &EndpointInfo, row: Value) -> Value {
    let Some((policies, can)) = route.endpoint.policy_parts() else { return row };
    if policies.get(route.endpoint.table_written(info)).is_none() {
        return row;
    }
    if let Some(action) = route.endpoint.policy_action() {
        op.line(format!(
            "The table's policy decides who may {} here: a refusal is `403` with code \
             `authorization.denied` (`params.reason`, `params.action`, and `params.column` for a \
             column rule).",
            action.as_str()
        ));
        op.respond("403", errors.error("The policy does not allow this write."));
        return row;
    }
    if can.is_empty() || row.is_null() {
        return row;
    }
    let names: Vec<&str> = can.iter().map(|a| a.as_str()).collect();
    op.line(format!("Each row has `_can`: whether the caller may {} it, by the table's policy.", names.join(" / ")));
    let properties: serde_json::Map<String, Value> = names
        .iter()
        .map(|n| (n.to_string(), json!({ "type": "boolean" })))
        .collect();
    let required: Vec<&str> = names.clone();
    json!({ "allOf": [row, {
        "type": "object",
        "properties": { "_can": { "type": "object", "properties": properties, "required": required, "additionalProperties": false } },
        "required": ["_can"],
    }] })
}

/// The `$ref` of the rows the endpoint returns.
fn row_of<S: 'static>(components: &mut Components, route: &Route<S>, info: &EndpointInfo) -> Value {
    let presenter = route.endpoint.presenter().cloned().unwrap_or_default();
    let includes = route
        .endpoint
        .query_rules()
        .map(|r| r.includes.as_slice())
        .unwrap_or(&[]);
    let shape = RowShape {
        picked: presenter.fields_of.is_some(),
        hooks: route.endpoint.hooks_reshape_rows(),
        includes,
        ..RowShape::of(info.table, &presenter)
    };
    row::row(components, &shape)
}

fn summary(info: &EndpointInfo) -> String {
    use crate::context::EndpointKind as K;
    let r = info.resource;
    match info.kind {
        K::Insert => format!("Create a {r} item"),
        K::Upsert => format!("Create or update a {r} item"),
        K::BulkInsert => format!("Create many {r} items"),
        K::BulkPatch => format!("Patch many {r} items"),
        K::BulkDelete if info.soft_delete.is_some() => format!("Soft delete many {r} items"),
        K::BulkDelete => format!("Delete many {r} items"),
        K::BulkForceDelete => format!("Permanently delete many {r} items"),
        K::PatchWhere => format!("Patch the {r} items a filter matches"),
        K::DeleteWhere if info.soft_delete.is_some() => format!("Soft delete the {r} items a filter matches"),
        K::DeleteWhere => format!("Delete the {r} items a filter matches"),
        K::Paginate => format!("List {r}, one page at a time"),
        K::CursorPaginate => format!("List {r}, one page at a time (cursor)"),
        K::Search => format!("Search {r}"),
        K::ListAll => format!("List all {r}"),
        K::Show => format!("Get a {r} item"),
        K::Update => format!("Update a {r} item"),
        K::Patch => format!("Patch a {r} item"),
        K::Delete if info.soft_delete.is_some() => format!("Soft delete a {r} item"),
        K::Delete => format!("Delete a {r} item"),
        K::ForceDelete => format!("Permanently delete a {r} item"),
        K::Attach => format!("Link {r} items"),
        K::Detach => format!("Unlink a {r} item"),
        K::Sync => format!("Set the linked {r} items"),
        K::Custom => format!("Custom {r} endpoint"),
    }
}

/// `Nested under users/{user_id}: ...`
fn parents_line(parents: &[Parent]) -> String {
    let path: Vec<String> = parents
        .iter()
        .map(|p| format!("{}/{{{}}}", p.segment, p.param.unwrap_or("?")))
        .collect();
    let belongs = if parents.len() > 1 { " and belong to the one before it" } else { "" };
    format!("Nested under `{}`: each parent item must exist{belongs} (404 otherwise).", path.join("/"))
}
