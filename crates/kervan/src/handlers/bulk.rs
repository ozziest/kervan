//! What the bulk handlers (`bulk_insert`, `bulk_patch`, `bulk_delete`) share: reading the list
//! from the body, the item limit, finding every row of `ids`, and per-item validation errors.

use serde_json::Value;

use super::shared::{Deleted, Step, base_detail, base_query, scope_query, step};
use crate::context::EndpointInfo;
use crate::db::Db;
use crate::endpoints::BulkLimit;
use crate::error::{ApiError, Halt};
use crate::http::{BodyKind, Request};
use crate::parents::{Parent, ParentLink};
use crate::record::Record;
use crate::schema::Column;
use crate::scope::Scopes;
use crate::value::{SqlValue, to_typed};

/// `400 bulk.malformed`: the body is not the JSON object the endpoint reads.
pub(crate) fn malformed(shape: &'static str) -> Halt {
    ApiError::bad_request("bulk.malformed", format!("The request body must be a JSON object like {shape}."))
        .param("expected", shape)
        .into()
}

/// The JSON object body of a bulk request. A form or multipart body cannot hold a list.
fn object<'a>(req: &'a Request, shape: &'static str) -> Result<&'a serde_json::Map<String, Value>, Halt> {
    match (req.body_kind(), req.body()) {
        (BodyKind::Json, Value::Object(map)) => Ok(map),
        _ => Err(malformed(shape)),
    }
}

/// The list under `key`, checked against the limit: `400 bulk.empty` when it is empty,
/// `400 bulk.too_many` above `.max_items(n)`.
fn list<'a>(
    map: &'a serde_json::Map<String, Value>,
    key: &str,
    shape: &'static str,
    limit: &BulkLimit,
) -> Result<&'a [Value], Halt> {
    let Some(Value::Array(items)) = map.get(key) else { return Err(malformed(shape)) };
    if items.is_empty() {
        return Err(ApiError::bad_request("bulk.empty", "The request has no items.").into());
    }
    if let Some(max) = limit.max()
        && items.len() > max
    {
        return Err(ApiError::bad_request("bulk.too_many", format!("The request may have at most {max} items."))
            .param("max", max)
            .into());
    }
    Ok(items)
}

pub(crate) const ITEMS_SHAPE: &str = r#"{"items": [{..}, ..]}"#;
pub(crate) const PATCH_SHAPE: &str = r#"{"ids": [..], "set": {..}}"#;
pub(crate) const DELETE_SHAPE: &str = r#"{"ids": [..]}"#;

/// Step `bulk.items` of `bulk_insert`: the items, each a JSON object.
pub(crate) fn read_items(req: &Request, limit: &BulkLimit) -> Result<Vec<Value>, Halt> {
    step("bulk.items");
    let items = list(object(req, ITEMS_SHAPE)?, "items", ITEMS_SHAPE, limit)?;
    if let Some(index) = items.iter().position(|item| !item.is_object()) {
        return Err(ApiError::bad_request("bulk.malformed", "Every item must be a JSON object.")
            .param("expected", ITEMS_SHAPE)
            .param("index", index)
            .into());
    }
    Ok(items.to_vec())
}

/// The ids of `bulk_patch` and `bulk_delete`, typed for the primary key, without repeats (the
/// first one counts). An id that does not fit the key is `400 bulk.id_unacceptable` with its
/// index.
pub(crate) struct Ids {
    /// As sent (JSON), for the response and `params.missing`.
    pub json: Vec<Value>,
    /// Typed, for the query and to match the rows found.
    pub typed: Vec<SqlValue>,
}

/// Step `bulk.ids`: reads `ids` (and checks the limit).
pub(crate) fn read_ids(req: &Request, pk: Column, limit: &BulkLimit, shape: &'static str) -> Result<Ids, Halt> {
    step("bulk.ids");
    let ids = list(object(req, shape)?, "ids", shape, limit)?;
    let mut out = Ids { json: Vec::new(), typed: Vec::new() };
    for (index, id) in ids.iter().enumerate() {
        let typed = to_typed(pk, id)
            .ok()
            .filter(|_| !id.is_null())
            .ok_or_else(|| {
                Halt::from(
                    ApiError::bad_request("bulk.id_unacceptable", "An id in `ids` does not fit the primary key.")
                        .param("index", index),
                )
            })?;
        if !out.typed.contains(&typed) {
            out.typed.push(typed);
            out.json.push(id.clone());
        }
    }
    Ok(out)
}

/// Steps `query.base`, the row scope and `query.find`: every row of `ids` the endpoint may see
/// (parent, `where_eq`, row scope, soft delete), in the order of `ids`. One that is not found is
/// `404 item.not_found` with the missing ids in `params.missing`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn find_rows(
    db: &Db,
    req: &Request,
    endpoint: &EndpointInfo,
    ids: &Ids,
    deleted: Deleted,
    parent: Option<&ParentLink>,
    scope: &[(Column, Value)],
    row_scopes: &Scopes,
) -> Result<Vec<Record>, Halt> {
    let table = endpoint.table;
    let pk = table.primary_key;
    step("query.base");
    let mut query = base_query(endpoint, deleted, parent, scope)?;
    query.where_in(pk, ids.typed.clone())?;
    scope_query(row_scopes, table, req, db, &mut query).await?;
    step("query.find");
    let found = db.all(&query).await?;
    let mut rows = Vec::with_capacity(ids.typed.len());
    let mut missing = Vec::new();
    for (typed, json) in ids.typed.iter().zip(&ids.json) {
        let row = found.iter().find(|row| {
            row.get(pk)
                .and_then(|value| to_typed(pk, value).ok())
                .is_some_and(|value| value == *typed)
        });
        match row {
            Some(row) => rows.push(row.clone()),
            None => missing.push(json.clone()),
        }
    }
    if !missing.is_empty() {
        return Err(ApiError::not_found(
            "item.not_found",
            format!("Not every item is found on {}; nothing was written.", table.name),
        )
        .param("table", table.name)
        .param("missing", missing)
        .into());
    }
    Ok(rows)
}

/// `--explain` lines of `read_ids` + `find_rows`.
pub(crate) fn find_steps(
    info: &EndpointInfo,
    limit: &BulkLimit,
    deleted: Deleted,
    parents: &[Parent],
    scope: &[(Column, Value)],
    row_scopes: &Scopes,
) -> Vec<Step> {
    let mut steps = vec![Step::new("bulk.ids", limit_detail("ids", limit))];
    steps.push(Step::new("query.base", base_detail(info, deleted, parents, &["pk IN {ids}"], scope)));
    steps.extend(row_scopes.steps(info.table.name));
    steps.push(Step::new("query.find", "every id must be found → 404 with params.missing"));
    steps
}

/// `items: 1 to 100 · all or none`
pub(crate) fn limit_detail(what: &str, limit: &BulkLimit) -> String {
    match limit.max() {
        Some(max) => format!("{what}: 1 to {max} · all or none"),
        None => format!("{what}: 1 or more (unlimited) · all or none"),
    }
}

/// The validation problems of the items, gathered before anything is written. `key` is the
/// item's index (`bulk_insert`) or id (`bulk_patch`).
#[derive(Default)]
pub(crate) struct ItemErrors(Vec<(String, crate::error::FieldErrors)>);

impl ItemErrors {
    /// Keeps a `400 validation` of one item for the response; any other error stops the request
    /// now, as it would on the single-row endpoint.
    pub(crate) fn keep<T>(&mut self, key: String, result: Result<T, Halt>) -> Result<Option<T>, Halt> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(Halt::Api(error)) if error.code == "validation" && !error.errors.is_empty() => {
                self.0.push((key, error.errors));
                Ok(None)
            }
            Err(halt) => Err(halt),
        }
    }

    /// `400 validation` with `items` when any item failed.
    pub(crate) fn check(self) -> Result<(), Halt> {
        if self.0.is_empty() { Ok(()) } else { Err(ApiError::bulk_validation(self.0).into()) }
    }
}

/// The key of an id in `items` errors: the id as text (`7`, `"a1b2.."` → `a1b2..`).
pub(crate) fn id_key(id: &Value) -> String {
    match id {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
