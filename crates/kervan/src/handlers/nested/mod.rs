//! `.nested(..)` on `insert`: the related rows sent in the same body.
//!
//! 1. `parse`     the body key of each relation → rows to create or keys to link; shape errors
//!    (not an object, too many items, a key that is not in `.create([..])`) are field errors
//! 2. `authorize` each row to create runs its own table's create policy → 403
//! 3. `validate`  each row to create: its rules + column types; errors under the full path
//!    (`author.email`, `comments.3.body`), reported together with the parent's
//! 4. `check`     each key to link is a row the client may see (scope, soft delete) → 400
//! 5. `write`     has_one before the parent row (its key goes into the parent's foreign key),
//!    has_many and through after it (Kervan sets their foreign key / pivot row)

mod checks;
mod describe;
mod parse;
mod remove;
mod write;

pub(crate) use checks::{authorize, check, validate};
pub(crate) use describe::{input_steps, write_steps};
pub(crate) use parse::parse;
pub(crate) use write::{Run, syncing, write_after, write_before};

use serde_json::Value;

use crate::endpoints::Nested;
use crate::error::Halt;
use crate::http::Request;
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::RelationKind;

pub(crate) type FieldErrors = Vec<(String, Vec<Message>)>;

/// What the body sent for one relation: rows to create (one for has_one), or keys of existing
/// rows (one for has_one), without duplicates. `before_insert` sees it too.
pub(crate) use crate::context::NestedPayload as Payload;

pub(crate) struct Entry<'a, S> {
    pub nested: &'a Nested<S>,
    pub payload: Payload,
    /// `Link`: the rows found by `check`, in the order of the keys.
    pub linked: Vec<Record>,
}

fn error(errors: &mut FieldErrors, path: impl Into<String>, message: Message) {
    let path = path.into();
    match errors.iter_mut().find(|(p, _)| *p == path) {
        Some((_, list)) => list.push(message),
        None => errors.push((path, vec![message])),
    }
}

/// The response keys: each written relation through its view.
pub(crate) fn present<S>(
    list: &[Nested<S>],
    written: &[(&'static str, Vec<Record>)],
    req: &Request,
    body: &mut Value,
) -> Result<(), Halt> {
    let Some(object) = body.as_object_mut() else { return Ok(()) };
    for (name, rows) in written {
        let Some(nested) = list.iter().find(|n| n.name() == *name) else { continue };
        let shaped: Vec<Value> = rows
            .iter()
            .map(|r| shape(nested, r, req))
            .collect::<Result<_, _>>()?;
        let value = match nested.kind {
            RelationKind::HasOne => shaped.into_iter().next().unwrap_or(Value::Null),
            _ => Value::Array(shaped),
        };
        object.insert((*name).to_string(), value);
    }
    Ok(())
}

/// The written row through the relation's view (no step of its own: `nested.<name>` covers it).
fn shape<S>(nested: &Nested<S>, row: &Record, req: &Request) -> Result<Value, Halt> {
    if nested.presenter.is_empty() {
        return Ok(row.to_json());
    }
    Ok(nested.presenter.apply(row.clone(), req, None)?.into_json())
}

/// Hands each relation's input to `before_insert` (`ctx.nested_rows(..)`), and takes it back
/// after, with the hook's changes.
pub(crate) fn lend<S>(entries: &mut [Entry<'_, S>]) -> Vec<(&'static str, Payload)> {
    entries
        .iter_mut()
        .map(|e| (e.nested.name(), std::mem::replace(&mut e.payload, Payload::Link(Vec::new()))))
        .collect()
}

pub(crate) fn take_back<S>(entries: &mut [Entry<'_, S>], input: Vec<(&'static str, Payload)>) {
    for (name, payload) in input {
        if let Some(entry) = entries.iter_mut().find(|e| e.nested.name() == name) {
            entry.payload = payload;
        }
    }
}
