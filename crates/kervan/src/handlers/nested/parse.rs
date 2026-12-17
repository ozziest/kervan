use std::sync::Arc;

use serde_json::Value;

use super::*;
use crate::endpoints::Nested;
use crate::endpoints::nested::InputCall;
use crate::error::Halt;
use crate::handlers::link::dedup;
use crate::handlers::shared::step;
use crate::i18n::Message;
use crate::policy::Action;
use crate::record::Record;
use crate::schema::RelationKind;
use crate::value::to_typed;

/// Step 1. Relations the body does not send are left out. A relation with `.input(hook)` runs
/// its hook here; the hook may set parent columns in `form`.
pub(crate) async fn parse<'a, S: Send + Sync + 'static>(
    run: &Run<'_, S>,
    list: &'a [Nested<S>],
    form: &mut Record,
    errors: &mut FieldErrors,
) -> Result<Vec<Entry<'a, S>>, Halt> {
    let body = run.req.body();
    let Some(object) = body.as_object() else { return Ok(Vec::new()) };
    let mut entries = Vec::new();
    for nested in list {
        let key = nested.key_in_body();
        let Some(value) = object.get(key) else { continue };
        if nested.kind == RelationKind::HasOne && object.contains_key(nested.relation.local.name) {
            // Both `author` and `user_id`: the client must pick one.
            error(
                errors,
                nested.relation.local.name,
                Message::new("prohibited").with("field", nested.relation.local.name),
            );
            continue;
        }
        let payload = match &nested.input {
            Some(input) => {
                step(&format!("nested.{}.input", nested.name()));
                let call = InputCall {
                    req: run.req.clone(),
                    db: run.db.clone(),
                    state: Arc::clone(run.state),
                    endpoint: run.endpoint,
                    action: run.action,
                    name: key,
                    value: value.clone(),
                    parent: form.clone(),
                };
                let (parent, output) = (input.run)(call).await?;
                *form = parent;
                given(key, nested, output, errors)?
            }
            None => from_body(key, value, nested, run.action, errors),
        };
        if let Some(payload) = payload {
            entries.push(Entry { nested, payload, linked: Vec::new() });
        }
    }
    Ok(entries)
}

/// The client's own body: the documented shape of each kind.
fn from_body<S>(
    key: &str,
    value: &Value,
    nested: &Nested<S>,
    action: Action,
    errors: &mut FieldErrors,
) -> Option<Payload> {
    match nested.kind {
        RelationKind::HasOne => has_one(key, value, nested, action, errors),
        RelationKind::HasMany => list_of(key, value, nested, errors).map(|items| {
            let rows = items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| create_row(&format!("{key}.{i}"), item, nested, action, errors))
                .collect();
            Payload::Create(rows)
        }),
        RelationKind::Through => list_of(key, value, nested, errors).map(|items| {
            check_keys(key, items, nested, errors);
            Payload::Link(dedup(items))
        }),
    }
}

fn check_keys<S>(key: &str, items: &[Value], nested: &Nested<S>, errors: &mut FieldErrors) {
    let key_column = nested.relation.remote;
    for (i, id) in items.iter().enumerate() {
        if id.is_null() {
            error(errors, format!("{key}.{i}"), Message::new("required").with("field", key));
        } else if let Err(e) = to_typed(key_column, id) {
            error(errors, format!("{key}.{i}"), *e.msg);
        }
    }
}

/// What an `.input(hook)` gave: it must fit the relation's modes (a programming error
/// otherwise, so a 500 that names the hook), and the list limits hold as for a client body.
fn given<S>(
    key: &str,
    nested: &Nested<S>,
    output: Option<Payload>,
    errors: &mut FieldErrors,
) -> Result<Option<Payload>, Halt> {
    let hook = nested.input.as_ref().map_or("", |i| i.hook);
    let wrong = |what: &str| Halt::internal(format!("nested {}: the .input hook {hook} {what}", nested.name()));
    let Some(output) = output else {
        return Err(wrong("gave nothing: call ctx.create(rows) or ctx.link(keys)"));
    };
    let count = match &output {
        Payload::Create(rows) => rows.len(),
        Payload::Link(keys) => keys.len(),
    };
    match (&output, nested.kind) {
        (Payload::Create(_), RelationKind::Through) => return Err(wrong("created rows, but a through relation links")),
        (Payload::Link(_), RelationKind::HasMany) => {
            return Err(wrong("gave keys, but a has_many relation creates rows"));
        }
        (Payload::Link(_), RelationKind::HasOne) if !nested.link => {
            return Err(wrong("gave a key, but this has_one does not link (add .link())"));
        }
        (Payload::Create(_), RelationKind::HasOne) if nested.create.is_none() => {
            return Err(wrong("created a row, but this has_one only links (add .create([..]))"));
        }
        (_, RelationKind::HasOne) if count > 1 => return Err(wrong("gave more than one row for a has_one")),
        // Nothing to write for a has_one: as if the body did not send it.
        (_, RelationKind::HasOne) if count == 0 => return Ok(None),
        _ => {}
    }
    let max = nested.max_items.unwrap_or(usize::MAX);
    if nested.kind != RelationKind::HasOne && count > max {
        error(errors, key, Message::new("max.items").with("field", key).with("n", max));
        return Ok(None);
    }
    Ok(Some(match output {
        Payload::Link(keys) => {
            check_keys(key, &keys, nested, errors);
            Payload::Link(dedup(&keys))
        }
        create => create,
    }))
}

fn has_one<S>(
    key: &str,
    value: &Value,
    nested: &Nested<S>,
    action: Action,
    errors: &mut FieldErrors,
) -> Option<Payload> {
    let Some(object) = value.as_object() else {
        error(errors, key, Message::new("object").with("field", key));
        return None;
    };
    let id_name = nested.relation.remote.name;
    let names_a_row = object.len() == 1 && object.contains_key(id_name);
    if nested.link && (names_a_row || nested.create.is_none()) {
        for other in object.keys().filter(|k| *k != id_name) {
            error(errors, format!("{key}.{other}"), Message::new("not_allowed"));
        }
        let path = format!("{key}.{id_name}");
        match object.get(id_name) {
            None | Some(Value::Null) => error(errors, path, Message::new("required").with("field", id_name)),
            Some(id) => match to_typed(nested.relation.remote, id) {
                Ok(_) => return Some(Payload::Link(vec![id.clone()])),
                Err(e) => error(errors, path, *e.msg),
            },
        }
        return None;
    }
    create_row(key, value, nested, action, errors).map(|row| Payload::Create(vec![row]))
}

/// A has_many / through list: an array of at most `max_items`.
fn list_of<'v, S>(key: &str, value: &'v Value, nested: &Nested<S>, errors: &mut FieldErrors) -> Option<&'v Vec<Value>> {
    let Some(items) = value.as_array() else {
        error(errors, key, Message::new("array").with("field", key));
        return None;
    };
    let max = nested.max_items.unwrap_or(0);
    if items.len() > max {
        error(errors, key, Message::new("max.items").with("field", key).with("n", max));
        return None;
    }
    Some(items)
}

/// One row to create: only the `.create([..])` columns; any other key is an error.
fn create_row<S>(
    path: &str,
    value: &Value,
    nested: &Nested<S>,
    action: Action,
    errors: &mut FieldErrors,
) -> Option<Record> {
    let Some(object) = value.as_object() else {
        error(errors, path, Message::new("object").with("field", path));
        return None;
    };
    let mut columns = nested.create.clone().unwrap_or_default();
    // `.sync()` on update / patch: a row may name the stored row it changes.
    if super::syncing(nested, action) {
        columns.push(nested.view.table.primary_key);
    }
    let mut ok = true;
    for key in object.keys() {
        if !columns.iter().any(|c| c.name == key) {
            error(errors, format!("{path}.{key}"), Message::new("not_allowed"));
            ok = false;
        }
    }
    let mut row = Record::new();
    for column in &columns {
        if let Some(value) = object.get(column.name) {
            row.set(*column, value.clone());
        }
    }
    ok.then_some(row)
}
