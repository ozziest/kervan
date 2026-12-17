//! insert, update, patch, delete and force_delete.

use serde_json::{Value, json};

use super::body::{self, Body};
use super::operation::Op;
use super::registry::Components;
use super::responses::{Errors, json_body};
use crate::endpoints::{Insert, Patch, Update, Upsert};
use crate::form::Form;
use crate::schema::{Column, Relation};

const OVERWRITTEN: &str = "a sent value is overwritten.";

pub(crate) fn insert<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &Insert<S>, row: Value) {
    let mut notes = Vec::new();
    // `form.bind_parent`: the innermost parent's link column comes from the URL.
    if let Some(parent) = op.parents.last()
        && let (Some(link), Some(param)) = (parent.link, parent.param)
    {
        op.line(format!("`{}` is taken from `{{{param}}}`.", link.name));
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
    let (extra, row) = super::nested::document(op, components, &e.nested, false, row);
    write_with(op, components, errors, &e.form, true, notes, extra);
    op.respond("201", json_body("The created item.", row));
}

pub(crate) fn upsert<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &Upsert<S>, row: Value) {
    let conflict: Vec<&str> = e.conflict.iter().map(|c| c.name).collect();
    op.line(format!(
        "Creates the item, or updates the item with the same `{}`. Every request must send {}.",
        conflict.join("`, `"),
        if conflict.len() == 1 { "it" } else { "them" }
    ));
    let mut notes: Vec<(Column, String)> = e
        .conflict
        .iter()
        .map(|c| (*c, "Finds the existing item; required.".to_string()))
        .collect();
    if let Some((created, updated)) = e.timestamps {
        op.line(format!(
            "`{}` and `{}` are set to the current time; an updated item keeps its `{}`.",
            created.name, updated.name, created.name
        ));
        for column in [created, updated] {
            notes.push((column, format!("Set to the current time; {OVERWRITTEN}")));
        }
    }
    references(op, &mut notes, &e.references);
    write(op, components, errors, &e.form, true, notes);
    op.respond("200", json_body("The updated item.", row.clone()));
    op.respond("201", json_body("The created item.", row));
}

pub(crate) fn update<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &Update<S>, row: Value) {
    op.line("Writes only the sent fillable fields. The rules check the sent fields.");
    let item =
        ItemForm { form: &e.form, touch: e.touch, relations: &e.references, list_required: true, nested: &e.nested };
    item_write(op, components, errors, &item, row);
}

pub(crate) fn patch<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &Patch<S>, row: Value) {
    op.line(
        "Writes only the sent fillable fields. The rules check the stored item with the sent fields on top, so \
         `required` fields need not be sent again.",
    );
    let item =
        ItemForm { form: &e.form, touch: e.touch, relations: &e.references, list_required: false, nested: &e.nested };
    item_write(op, components, errors, &item, row);
}

pub(crate) fn delete(op: &mut Op<'_>, errors: &Errors, force: bool) {
    let line = match (force, op.info.soft_delete) {
        (true, _) => "Removes the item from the table, soft-deleted or not.".to_string(),
        (false, Some(column)) => format!(
            "Soft delete: sets `{}` to the current time. The item stays in the table; reads leave it out.",
            column.name
        ),
        (false, None) => "Removes the item from the table.".to_string(),
    };
    op.line(line);
    if !force {
        soft_deleted_is_missing(op);
    }
    op.respond("204", json!({ "description": "Deleted. No body." }));
    op.respond("400", errors.error("A path parameter is not accepted."));
    op.not_found(errors);
}

/// attach, detach, sync: they write rows of the pivot table, never of this table.
pub(crate) fn link<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &crate::endpoints::Link<S>) {
    use crate::endpoints::LinkAction;
    let (Some(relation), Some(pivot)) = (op.info.through, op.info.through.and_then(|r| r.pivot)) else { return };
    let key = super::schema::output(&relation.remote);
    let list = json!({ "type": "array", "items": key });
    op.line(format!(
        "Writes rows of `{}` (the links), never of `{}`. Only `{}` items the client may see are counted and linked.",
        pivot.table(),
        op.info.table.name,
        op.info.table.name
    ));
    if e.action == LinkAction::Detach {
        op.line("Removes the link; the item itself stays. An item that is not linked is not found.");
        op.respond("204", json!({ "description": "Unlinked. No body." }));
        op.respond("400", errors.error("A path parameter is not accepted."));
        op.not_found(errors);
        return;
    }
    let what = if e.action == LinkAction::Attach {
        "Links these items; items already linked are left as they are."
    } else {
        "The links become exactly these items: missing ones are linked, others are unlinked, in one transaction."
    };
    op.line(what);
    let body = components.add(
        &format!("{}.body", op.name),
        json!({
            "type": "object",
            "properties": { "ids": {
                "type": "array",
                "items": key,
                "maxItems": e.max_ids,
                "description": format!("Values of `{}`.", relation.remote.qualified()),
            } },
            "required": ["ids"],
            "additionalProperties": false,
        }),
    );
    op.value["requestBody"] = json!({ "required": true, "content": { "application/json": { "schema": body } } });
    let mut result = json!({ "type": "object", "properties": { "attached": list }, "required": ["attached"] });
    if e.action == LinkAction::Sync {
        result["properties"]["detached"] = list;
        result["required"] = json!(["attached", "detached"]);
    }
    let result = components.add(&format!("{}.result", op.name), result);
    op.respond("200", json_body("What changed: the keys linked and unlinked by this request.", result));
    op.respond("400", errors.invalid());
}

/// What update and patch share.
struct ItemForm<'a, S> {
    form: &'a Form,
    touch: Option<Column>,
    relations: &'a [Relation],
    list_required: bool,
    nested: &'a [crate::endpoints::Nested<S>],
}

fn item_write<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, item: &ItemForm<'_, S>, row: Value) {
    let mut notes = Vec::new();
    if let Some(column) = item.touch {
        op.line(format!("`{}` is set to the current time.", column.name));
        notes.push((column, format!("Set to the current time; {OVERWRITTEN}")));
    }
    references(op, &mut notes, item.relations);
    soft_deleted_is_missing(op);
    let (extra, row) = super::nested::document(op, components, item.nested, true, row);
    write_with(op, components, errors, item.form, item.list_required, notes, extra);
    op.respond("200", json_body("The updated item.", row));
    op.not_found(errors);
}

/// `must_exist`: a set foreign key must point at an existing row.
fn references(op: &mut Op<'_>, notes: &mut Vec<(Column, String)>, relations: &[Relation]) {
    for relation in relations {
        let (local, remote) = (relation.local, relation.remote);
        op.line(format!("`{}`, when set, must be an existing `{}` (400 otherwise).", local.name, remote.qualified()));
        notes.push((local, format!("When set, must be an existing `{}`.", remote.qualified())));
    }
}

fn soft_deleted_is_missing(op: &mut Op<'_>) {
    if op.info.soft_delete.is_some() {
        op.line("A soft-deleted item is not found (404).");
    }
}

/// The body and the responses every write has.
fn write(
    op: &mut Op<'_>,
    components: &mut Components,
    errors: &Errors,
    form: &Form,
    list_required: bool,
    notes: Vec<(Column, String)>,
) {
    write_with(op, components, errors, form, list_required, notes, serde_json::Map::new());
}

fn write_with(
    op: &mut Op<'_>,
    components: &mut Components,
    errors: &Errors,
    form: &Form,
    list_required: bool,
    notes: Vec<(Column, String)>,
    extra: serde_json::Map<String, Value>,
) {
    let name = format!("{}.body", op.name);
    op.value["requestBody"] = body::request_body(components, &name, &Body { form, list_required, notes, extra });
    op.respond("400", errors.invalid());
    op.respond("413", errors.error("The body (or one uploaded file) is too large."));
}
