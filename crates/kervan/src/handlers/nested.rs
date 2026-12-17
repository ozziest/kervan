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

use sea_query::{Expr, Query};
use serde_json::Value;

use super::link::{dedup, same, typed_all, typed_one};
use super::shared::step;
use crate::db::Db;
use crate::endpoints::Nested;
use crate::error::Halt;
use crate::http::Request;
use crate::i18n::Message;
use crate::policy::{Action, Policies};
use crate::query::SelectQuery;
use crate::record::Record;
use crate::schema::RelationKind;
use crate::scope::Scopes;
use crate::value::to_typed;

pub(crate) type FieldErrors = Vec<(String, Vec<Message>)>;

/// What the body sent for one relation.
pub(crate) enum Payload {
    /// Rows to create (one for has_one).
    Create(Vec<Record>),
    /// Keys of existing rows (one for has_one), without duplicates.
    Link(Vec<Value>),
}

pub(crate) struct Entry<'a> {
    pub nested: &'a Nested,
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

/// Step 1. Relations the body does not send are left out.
pub(crate) fn parse<'a>(body: &Value, list: &'a [Nested], errors: &mut FieldErrors) -> Vec<Entry<'a>> {
    let Some(object) = body.as_object() else { return Vec::new() };
    let mut entries = Vec::new();
    for nested in list {
        let key = nested.name();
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
        let payload = match nested.kind {
            RelationKind::HasOne => has_one(key, value, nested, errors),
            RelationKind::HasMany => list_of(key, value, nested, errors).map(|items| {
                let rows = items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| create_row(&format!("{key}.{i}"), item, nested, errors))
                    .collect();
                Payload::Create(rows)
            }),
            RelationKind::Through => list_of(key, value, nested, errors).map(|items| {
                let key_column = nested.relation.remote;
                for (i, id) in items.iter().enumerate() {
                    if id.is_null() {
                        error(errors, format!("{key}.{i}"), Message::new("required").with("field", key));
                    } else if let Err(e) = to_typed(key_column, id) {
                        error(errors, format!("{key}.{i}"), *e.msg);
                    }
                }
                Payload::Link(dedup(items))
            }),
        };
        if let Some(payload) = payload {
            entries.push(Entry { nested, payload, linked: Vec::new() });
        }
    }
    entries
}

fn has_one(key: &str, value: &Value, nested: &Nested, errors: &mut FieldErrors) -> Option<Payload> {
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
    create_row(key, value, nested, errors).map(|row| Payload::Create(vec![row]))
}

/// A has_many / through list: an array of at most `max_items`.
fn list_of<'v>(key: &str, value: &'v Value, nested: &Nested, errors: &mut FieldErrors) -> Option<&'v Vec<Value>> {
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
fn create_row(path: &str, value: &Value, nested: &Nested, errors: &mut FieldErrors) -> Option<Record> {
    let Some(object) = value.as_object() else {
        error(errors, path, Message::new("object").with("field", path));
        return None;
    };
    let columns = nested.create.as_deref().unwrap_or(&[]);
    let mut ok = true;
    for key in object.keys() {
        if !columns.iter().any(|c| c.name == key) {
            error(errors, format!("{path}.{key}"), Message::new("not_allowed"));
            ok = false;
        }
    }
    let mut row = Record::new();
    for column in columns {
        if let Some(value) = object.get(column.name) {
            row.set(*column, value.clone());
        }
    }
    ok.then_some(row)
}

/// Step 2: the create policy of each related table, on each row to create.
pub(crate) async fn authorize(entries: &[Entry<'_>], policies: &Policies, req: &Request, db: &Db) -> Result<(), Halt> {
    for entry in entries {
        if let Payload::Create(rows) = &entry.payload {
            let table = entry.nested.view.table.name;
            for row in rows {
                policies
                    .authorize(table, req, db, Action::Create, None, row)
                    .await?;
            }
        }
    }
    Ok(())
}

/// Step 3: rules and column types of each row to create, under its full path.
pub(crate) fn validate(entries: &[Entry<'_>], req: &Request, errors: &mut FieldErrors) {
    for entry in entries {
        let Payload::Create(rows) = &entry.payload else { continue };
        let nested = entry.nested;
        for (i, row) in rows.iter().enumerate() {
            let prefix = match nested.kind {
                RelationKind::HasOne => nested.name().to_string(),
                _ => format!("{}.{i}", nested.name()),
            };
            let found = crate::form::field_errors(nested.view.table, nested.rules.as_ref(), row, row, req);
            for (field, messages) in found {
                for message in messages {
                    error(errors, format!("{prefix}.{field}"), message);
                }
            }
        }
    }
}

/// Step 4: every key to link is a row the client may see. Keeps the rows for the response.
pub(crate) async fn check(
    entries: &mut [Entry<'_>],
    scopes: &Scopes,
    req: &Request,
    db: &Db,
    errors: &mut FieldErrors,
) -> Result<(), Halt> {
    for entry in entries.iter_mut() {
        let Payload::Link(ids) = &entry.payload else { continue };
        if ids.is_empty() {
            continue;
        }
        let nested = entry.nested;
        let table = nested.view.table;
        let key = nested.relation.remote;
        let mut query = SelectQuery::new(table);
        if let Some(column) = nested.soft_delete {
            query.where_null(column)?;
        }
        if let Some(scope) = crate::scope::resolve(scopes, table.name, req, db).await? {
            scope.narrow(&mut query, db.backend())?;
        }
        query.where_in(key, typed_all(key, ids)?)?;
        // A row of another type (`.where_eq(..)` on the related table) cannot be linked.
        for eq in nested.relation.remote_fixed() {
            query.where_eq(eq.column, eq.json())?;
        }
        let found = db.all(&query).await?;
        let mut linked = Vec::new();
        let mut missing = false;
        for id in ids {
            match found
                .iter()
                .find(|r| r.get(key).is_some_and(|v| same(v, id)))
            {
                Some(row) => linked.push(row.clone()),
                None => missing = true,
            }
        }
        if missing {
            let path = match nested.kind {
                RelationKind::HasOne => format!("{}.{}", nested.name(), key.name),
                _ => nested.name().to_string(),
            };
            error(errors, path.clone(), Message::new("reference").with("field", path));
        }
        entry.linked = linked;
    }
    Ok(())
}

/// The relation's fixed columns (`.where_eq(..)`) on a new related row.
fn fix(nested: &Nested, row: &mut Record) {
    for eq in nested.relation.remote_fixed() {
        row.set(eq.column, eq.json());
    }
}

fn stamp(nested: &Nested, row: &mut Record) {
    if let Some((created, updated)) = nested.timestamps {
        crate::form::stamp(row, &[created, updated]);
    }
}

/// Step 5a, before the parent INSERT: has_one rows are created (or found) and their key goes
/// into the parent's foreign key.
pub(crate) async fn write_before(
    entries: &[Entry<'_>],
    db: &Db,
    form: &mut Record,
    written: &mut Vec<(&'static str, Vec<Record>)>,
) -> Result<(), Halt> {
    for entry in entries
        .iter()
        .filter(|e| e.nested.kind == RelationKind::HasOne)
    {
        let nested = entry.nested;
        step(&format!("nested.{}", nested.name()));
        let row = match &entry.payload {
            Payload::Create(rows) => {
                let mut row = rows.first().cloned().unwrap_or_default();
                fix(nested, &mut row);
                stamp(nested, &mut row);
                db.insert_row(nested.view.table, &row).await?
            }
            Payload::Link(_) => entry
                .linked
                .first()
                .cloned()
                .ok_or_else(|| Halt::internal("nested link without its row passed the check"))?,
        };
        let key = row.get(nested.relation.remote).cloned().ok_or_else(|| {
            Halt::internal(format!("nested {}: the row has no {}", nested.name(), nested.relation.remote.qualified()))
        })?;
        form.set(nested.relation.local, key);
        written.push((nested.name(), vec![row]));
    }
    Ok(())
}

/// Step 5b, after the parent INSERT: has_many rows with the parent's key, through pivot rows.
pub(crate) async fn write_after(
    entries: &[Entry<'_>],
    db: &Db,
    item: &Record,
    written: &mut Vec<(&'static str, Vec<Record>)>,
) -> Result<(), Halt> {
    for entry in entries
        .iter()
        .filter(|e| e.nested.kind != RelationKind::HasOne)
    {
        let nested = entry.nested;
        let relation = nested.relation;
        step(&format!("nested.{}", nested.name()));
        let parent_key = item.get(relation.local).cloned().ok_or_else(|| {
            Halt::internal(format!("nested {}: the row has no {}", nested.name(), relation.local.qualified()))
        })?;
        match (&entry.payload, relation.pivot) {
            (Payload::Create(rows), _) => {
                let mut stored = Vec::new();
                for row in rows {
                    let mut row = row.clone();
                    row.set(relation.remote, parent_key.clone());
                    fix(nested, &mut row);
                    stamp(nested, &mut row);
                    stored.push(db.insert_row(nested.view.table, &row).await?);
                }
                written.push((nested.name(), stored));
            }
            (Payload::Link(ids), Some(pivot)) => {
                if !ids.is_empty() {
                    let local = typed_one(pivot.local, &parent_key)?;
                    let now = Value::from(crate::value::format_timestamp(&crate::value::now()));
                    let stamps = nested
                        .pivot_timestamps
                        .iter()
                        .map(|c| typed_one(*c, &now))
                        .collect::<Result<Vec<_>, _>>()?;
                    // `.pivot_where_eq(..)`: every pivot row gets the fixed values.
                    let fixed: Vec<_> = relation.pivot_fixed().collect();
                    let mut columns = vec![pivot.local.name, pivot.remote.name];
                    columns.extend(nested.pivot_timestamps.iter().map(|c| c.name));
                    columns.extend(fixed.iter().map(|eq| eq.column.name));
                    let mut stmt = Query::insert();
                    stmt.into_table(pivot.table()).columns(columns);
                    for id in ids {
                        let mut row = vec![Expr::val(local.clone()), Expr::val(typed_one(pivot.remote, id)?)];
                        row.extend(stamps.iter().map(|v| Expr::val(v.clone())));
                        row.extend(fixed.iter().map(|eq| Expr::val(eq.sql())));
                        stmt.values(row)
                            .map_err(|e| Halt::internal(format!("cannot build INSERT: {e}")))?;
                    }
                    db.execute(&stmt).await?;
                }
                written.push((nested.name(), entry.linked.clone()));
            }
            (Payload::Link(_), None) => {
                return Err(Halt::internal("a has_many nested link passed the build checks"));
            }
        }
    }
    Ok(())
}

/// The response keys: each written relation through its view.
pub(crate) fn present(
    list: &[Nested],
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
fn shape(nested: &Nested, row: &Record, req: &Request) -> Result<Value, Halt> {
    if nested.presenter.is_empty() {
        return Ok(row.to_json());
    }
    Ok(nested.presenter.apply(row.clone(), req, None)?.into_json())
}

/// `--explain` detail of one relation's write.
pub(crate) fn describe(nested: &Nested) -> String {
    let relation = nested.relation;
    let target = relation.pivot.map_or(nested.view.table.name, |p| p.table());
    let mut detail = format!("INSERT INTO {target} · {} · {}", nested.modes(), relation.describe());
    if let Some(columns) = &nested.create {
        let names: Vec<&str> = columns.iter().map(|c| c.name).collect();
        detail.push_str(&format!(" · create [{}]", names.join(", ")));
    }
    if let Some(max) = nested.max_items {
        detail.push_str(&format!(" · at most {max}"));
    }
    detail
}
