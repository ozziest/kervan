use super::*;
use crate::db::Db;
use crate::error::Halt;
use crate::handlers::link::{same, typed_all};
use crate::http::Request;
use crate::i18n::Message;
use crate::policy::{Action, Policies};
use crate::query::SelectQuery;
use crate::schema::RelationKind;
use crate::scope::Scopes;

/// Step 2: the create policy of each related table, on each row to create. A `.sync()` row
/// that names a stored row is an update: its update policy runs when it is written.
pub(crate) async fn authorize<S>(
    entries: &[Entry<'_, S>],
    action: Action,
    policies: &Policies,
    req: &Request,
    db: &Db,
) -> Result<(), Halt> {
    for entry in entries {
        if let Payload::Create(rows) = &entry.payload {
            let table = entry.nested.view.table;
            let syncing = super::syncing(entry.nested, action);
            let creating = rows
                .iter()
                .filter(|r| !(syncing && r.contains(table.primary_key)));
            for (n, row) in creating.enumerate() {
                let table = table.name;
                policies
                    .authorize_row(table, req, db, Action::Create, None, row, n == 0)
                    .await?;
            }
        }
    }
    Ok(())
}

/// Step 3: rules and column types of each row to create, under its full path.
pub(crate) fn validate<S>(entries: &[Entry<'_, S>], req: &Request, errors: &mut FieldErrors) {
    for entry in entries {
        let Payload::Create(rows) = &entry.payload else { continue };
        let nested = entry.nested;
        for (i, row) in rows.iter().enumerate() {
            let prefix = match nested.kind {
                RelationKind::HasOne => nested.key_in_body().to_string(),
                _ => format!("{}.{i}", nested.key_in_body()),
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
pub(crate) async fn check<S>(
    entries: &mut [Entry<'_, S>],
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
                RelationKind::HasOne => format!("{}.{}", nested.key_in_body(), key.name),
                _ => nested.key_in_body().to_string(),
            };
            error(errors, path.clone(), Message::new("reference").with("field", path));
        }
        entry.linked = linked;
    }
    Ok(())
}
