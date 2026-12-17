//! bulk_insert, bulk_patch and bulk_delete.

use serde_json::{Value, json};

use super::body::{self, Body};
use super::operation::Op;
use super::registry::Components;
use super::responses::{Errors, json_body};
use crate::endpoints::{BulkInsert, BulkLimit, BulkPatch};
use crate::schema::{Column, Relation};

const OVERWRITTEN: &str = "a sent value is overwritten.";

pub(crate) fn insert<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &BulkInsert<S>, row: Value) {
    op.line(
        "Creates every item in one transaction, all or none. Every item is checked first; when any fails, nothing \
         is written and the 400 lists the failing items by their index in `items`.",
    );
    let mut notes = Vec::new();
    if let Some(parent) = op.parents.last()
        && let (Some(link), Some(param)) = (parent.link, parent.param)
    {
        op.line(format!("`{}` of every item is taken from `{{{param}}}`.", link.name));
        notes.push((link, format!("Taken from `{{{param}}}` in the URL; {OVERWRITTEN}")));
        for eq in parent.link_fixed() {
            op.line(format!("`{}` is always `{}`.", eq.column.name, eq.json()));
            notes.push((eq.column, format!("Always `{}` (the relation's fixed condition); {OVERWRITTEN}", eq.json())));
        }
    }
    if let Some((created, updated)) = e.timestamps {
        op.line(format!("`{}` and `{}` are set to the current time.", created.name, updated.name));
        for column in [created, updated] {
            notes.push((column, format!("Set to the current time; {OVERWRITTEN}")));
        }
    }
    references(op, &mut notes, &e.references);
    let item = item_schema(components, &format!("{}.item", op.name), &e.form, true, notes);
    let body = components.add(
        &format!("{}.body", op.name),
        json!({
            "type": "object",
            "properties": { "items": list(item, &e.limit) },
            "required": ["items"],
        }),
    );
    request(op, body);
    op.respond("201", json_body("The created items, in the order of `items`.", data(components, op, row)));
    responses(op, components, errors, &e.limit);
}

pub(crate) fn patch<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &BulkPatch<S>, row: Value) {
    op.line(
        "Writes the fields of `set` to every item of `ids`, in one transaction, all or none. The rules check each \
         stored item with `set` on top; when any fails, nothing is written and the 400 lists the failing items by id.",
    );
    let mut notes = Vec::new();
    if let Some(column) = e.touch {
        op.line(format!("`{}` is set to the current time.", column.name));
        notes.push((column, format!("Set to the current time; {OVERWRITTEN}")));
    }
    references(op, &mut notes, &e.references);
    not_found_line(op);
    let set = item_schema(components, &format!("{}.set", op.name), &e.form, false, notes);
    let body = components.add(
        &format!("{}.body", op.name),
        json!({
            "type": "object",
            "properties": { "ids": ids(op, &e.limit), "set": set },
            "required": ["ids", "set"],
        }),
    );
    request(op, body);
    op.respond("200", json_body("The updated items, in the order of `ids`.", data(components, op, row)));
    responses(op, components, errors, &e.limit);
    missing(op, errors);
}

pub(crate) fn delete(op: &mut Op<'_>, components: &mut Components, errors: &Errors, limit: &BulkLimit) {
    let force = op.info.kind == crate::context::EndpointKind::BulkForceDelete;
    op.line(match op.info.soft_delete {
        Some(_) if force => {
            "Deletes every item of `ids` for real, soft-deleted or not, in one transaction, all or none.".to_string()
        }
        Some(column) => format!(
            "Soft deletes every item of `ids` (sets `{}` to the current time), in one transaction, all or none.",
            column.name
        ),
        None => "Removes every item of `ids` from the table, in one transaction, all or none.".to_string(),
    });
    not_found_line(op);
    let body = components.add(
        &format!("{}.body", op.name),
        json!({
            "type": "object",
            "properties": { "ids": ids(op, limit) },
            "required": ["ids"],
            "additionalProperties": false,
        }),
    );
    request(op, body);
    let result = components.add(
        &format!("{}.result", op.name),
        json!({
            "type": "object",
            "properties": { "deleted": { "type": "integer", "minimum": 1, "description": "How many items were deleted." } },
            "required": ["deleted"],
        }),
    );
    op.respond("200", json_body("How many items were deleted.", result));
    responses(op, components, errors, limit);
    missing(op, errors);
}

/// The schema of one item (`bulk_insert`) or of `set` (`bulk_patch`), as the single-row write has it.
fn item_schema(
    components: &mut Components,
    name: &str,
    form: &crate::form::Form,
    list_required: bool,
    notes: Vec<(Column, String)>,
) -> Value {
    let body =
        body::request_body(components, name, &Body { form, list_required, notes, extra: serde_json::Map::new() });
    body["content"]["application/json"]["schema"].clone()
}

/// An array of `items`, with `maxItems` when the endpoint has `.max_items(n)`.
fn list(items: Value, limit: &BulkLimit) -> Value {
    let mut schema = json!({ "type": "array", "items": items, "minItems": 1 });
    if let Some(max) = limit.max() {
        schema["maxItems"] = json!(max);
    }
    schema
}

fn ids(op: &Op<'_>, limit: &BulkLimit) -> Value {
    let pk = op.info.table.primary_key;
    let mut schema = list(super::schema::output(&pk), limit);
    schema["description"] = json!(format!("Values of `{}`. A repeated id counts once.", pk.qualified()));
    schema
}

fn request(op: &mut Op<'_>, body: Value) {
    op.value["requestBody"] = json!({ "required": true, "content": { "application/json": { "schema": body } } });
}

/// `{ "data": [row, ..] }`
fn data(components: &mut Components, op: &Op<'_>, row: Value) -> Value {
    components.add(
        &format!("{}.result", op.name),
        json!({
            "type": "object",
            "properties": { "data": { "type": "array", "items": row } },
            "required": ["data"],
        }),
    )
}

/// The 400s and the 413 every bulk endpoint has.
fn responses(op: &mut Op<'_>, components: &mut Components, errors: &Errors, limit: &BulkLimit) {
    let bulk = components.add("BulkValidationErrors", super::schema::bulk_validation_errors());
    let too_many = match limit.max() {
        Some(max) => format!(" More than {max} items is `bulk.too_many`."),
        None => String::new(),
    };
    op.respond(
        "400",
        json_body(
            &format!(
                "A bad request (`bulk.malformed`, `bulk.empty`, `bulk.id_unacceptable` ..), validation errors of \
                 the fields (`errors`), or of the items (`items`).{too_many}"
            ),
            json!({ "oneOf": [errors.error_ref(), errors.validation_ref(), bulk] }),
        ),
    );
    op.respond("413", errors.error("The body is too large."));
}

fn missing(op: &mut Op<'_>, errors: &Errors) {
    if op.value["responses"].get("404").is_none() {
        op.respond(
            "404",
            errors.error("An item of `ids` is not found (`item.not_found`, the missing ids in `params.missing`)."),
        );
    }
}

fn not_found_line(op: &mut Op<'_>) {
    op.line(
        "Every id must be an item the client may see; when one is not found, nothing is written and the 404 \
         names the missing ids in `params.missing`.",
    );
    if op.info.soft_delete.is_some() && op.info.kind != crate::context::EndpointKind::BulkForceDelete {
        op.line("A soft-deleted item is not found.");
    }
}

/// `must_exist`: a set foreign key must point at an existing row.
fn references(op: &mut Op<'_>, notes: &mut Vec<(Column, String)>, relations: &[Relation]) {
    for relation in relations {
        let (local, remote) = (relation.local, relation.remote);
        op.line(format!("`{}`, when set, must be an existing `{}` (400 otherwise).", local.name, remote.qualified()));
        notes.push((local, format!("When set, must be an existing `{}`.", remote.qualified())));
    }
}

/// `?q=` of `patch_where` / `delete_where`, and the lines every one of them has.
fn filtered(op: &mut Op<'_>, components: &mut Components, select: &crate::endpoints::WhereRules, limit: &BulkLimit) {
    let mut params =
        super::params::query(components, &op.name, op.info.table, &select.query, super::params::Pages::None);
    if select.require_filter {
        for param in params.iter_mut().filter(|p| p["name"] == "q") {
            param["required"] = json!(true);
        }
        op.line("`q` is required: a request without a filter is `400 filter.required`.");
    }
    op.params(params);
    if let Some(max) = limit.max() {
        op.line(format!(
            "When the filter matches more than {max} items, nothing is written and the answer is `400 bulk.too_many`."
        ));
    }
    if op.info.soft_delete.is_some() {
        op.line("Soft-deleted items are left out.");
    }
}

pub(crate) fn patch_where<S>(
    op: &mut Op<'_>,
    components: &mut Components,
    errors: &Errors,
    e: &BulkPatch<S>,
    row: Value,
) {
    op.line(
        "Writes the fields of the body to every item the filter `q` matches, in one transaction, all or none. The \
         rules check each stored item with the body on top; when any fails, nothing is written and the 400 lists \
         the failing items by id.",
    );
    filtered(op, components, &e.select, &e.limit);
    let mut notes = Vec::new();
    if let Some(column) = e.touch {
        op.line(format!("`{}` is set to the current time.", column.name));
        notes.push((column, format!("Set to the current time; {OVERWRITTEN}")));
    }
    references(op, &mut notes, &e.references);
    let set = item_schema(components, &format!("{}.set", op.name), &e.form, false, notes);
    request(op, set);
    op.respond("200", json_body("The updated items, by primary key.", data(components, op, row)));
    responses(op, components, errors, &e.limit);
}

pub(crate) fn delete_where<S>(
    op: &mut Op<'_>,
    components: &mut Components,
    errors: &Errors,
    e: &crate::endpoints::BulkDelete<S>,
) {
    op.line(match op.info.soft_delete {
        Some(column) => format!(
            "Soft deletes every item the filter `q` matches (sets `{}` to the current time), in one transaction, all \
             or none.",
            column.name
        ),
        None => "Removes every item the filter `q` matches, in one transaction, all or none.".to_string(),
    });
    filtered(op, components, &e.select, &e.limit);
    let result = components.add(
        &format!("{}.result", op.name),
        json!({
            "type": "object",
            "properties": { "deleted": { "type": "integer", "minimum": 0, "description": "How many items were deleted." } },
            "required": ["deleted"],
        }),
    );
    op.respond("200", json_body("How many items were deleted.", result));
    responses(op, components, errors, &e.limit);
}
