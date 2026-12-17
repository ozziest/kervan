//! Build checks of `Resource::version` and `Api::etag_secret` (KERVAN-E103 to KERVAN-E106, KERVAN-E108).

use crate::endpoints::EndpointDef;
use crate::error::BuildError;
use crate::schema::{Column, ColumnType, Table};

/// What `Api::etag_secret(..)` gave: the key, or why there is none.
pub(crate) enum EtagKey {
    Missing,
    Short(usize),
    Key([u8; 32]),
}

impl EtagKey {
    pub(crate) fn new(secret: Option<&str>) -> Self {
        match secret {
            None => EtagKey::Missing,
            Some(s) if s.len() < 32 => EtagKey::Short(s.len()),
            Some(s) => EtagKey::Key(crate::etag::derive_key(s)),
        }
    }
}

/// The checks of one resource, and its `Version` when they pass.
pub(crate) fn resource<S>(
    at: &str,
    table: &'static Table,
    column: Option<Column>,
    require_if_match: bool,
    endpoints: &[EndpointDef<S>],
    key: &EtagKey,
    errors: &mut Vec<BuildError>,
) -> Option<crate::etag::Version> {
    let Some(column) = column else {
        if require_if_match {
            errors.push(BuildError::new(
                "KERVAN-E105",
                at,
                "require_if_match needs a version to compare, but the resource has no `.version(..)`.",
                "add `.version(UPDATED_AT)` (or an integer version column) to the resource, or remove require_if_match.",
            ));
        }
        return None;
    };
    let before = errors.len();
    column_fits(at, table, column, errors);
    for endpoint in endpoints {
        upkeep(at, column, endpoint, errors);
        if require_if_match {
            errors.extend(bulk_without_if_match(at, endpoint));
        }
    }
    let key = match key {
        EtagKey::Key(key) => Some(*key),
        EtagKey::Missing => {
            errors.push(BuildError::new(
                "KERVAN-E106",
                at,
                "version answers with ETags, which are keyed hashes, but the app has no ETag secret.",
                "add `api.etag_secret(&kervan::env::required(\"KERVAN_ETAG_SECRET\")?);` (at least 32 random bytes, e.g. `openssl rand -hex 32`).",
            ));
            None
        }
        EtagKey::Short(len) => {
            errors.push(BuildError::new(
                "KERVAN-E106",
                at,
                format!("the ETag secret has {len} bytes; it needs at least 32."),
                "use a longer random secret, e.g. `openssl rand -hex 32`.",
            ));
            None
        }
    };
    if errors.len() > before {
        return None;
    }
    key.map(|key| crate::etag::Version { column, require_if_match, key })
}

/// KERVAN-E108: `require_if_match` promises that no write lands without the client's version,
/// but `bulk_patch` and `bulk_delete` write many rows from one request, which has no `If-Match`
/// per row.
fn bulk_without_if_match<S>(at: &str, endpoint: &EndpointDef<S>) -> Option<BuildError> {
    let name = match endpoint {
        EndpointDef::BulkPatch(_) => "bulk_patch",
        EndpointDef::BulkDelete(_) => "bulk_delete",
        EndpointDef::BulkForceDelete(_) => "bulk_force_delete",
        EndpointDef::PatchWhere(_) => "patch_where",
        EndpointDef::DeleteWhere(_) => "delete_where",
        _ => return None,
    };
    Some(BuildError::new(
        "KERVAN-E108",
        format!("{at} · {name}"),
        format!("the resource has require_if_match, but {name} writes many rows without an If-Match for each."),
        format!("remove {name} from this resource, or drop require_if_match if unconditional writes are acceptable."),
    ))
}

/// KERVAN-E103: the version column belongs to the table and is a NOT NULL timestamp or integer.
fn column_fits(at: &str, table: &Table, column: Column, errors: &mut Vec<BuildError>) {
    if !table.contains(&column) {
        errors.push(BuildError::new(
            "KERVAN-E103",
            at,
            format!("version: {} does not belong to table {}.", column.qualified(), table.name),
            format!("use a column of {} (crate::schema::{}::*).", table.name, table.name),
        ));
        return;
    }
    let kind_ok = matches!(column.ty, ColumnType::Timestamp | ColumnType::Integer | ColumnType::BigInt);
    if column == table.primary_key || !kind_ok || column.nullable {
        errors.push(BuildError::new(
            "KERVAN-E103",
            at,
            format!(
                "version: {} must be a NOT NULL timestamp or integer column other than the primary key, but it is {}{}.",
                column.qualified(),
                column.ty.label(),
                if column.nullable { " NULL" } else { "" }
            ),
            "use `updated_at TIMESTAMPTZ NOT NULL` (written by touch/timestamps) or `version BIGINT NOT NULL DEFAULT 1`.",
        ));
    }
}

/// KERVAN-E104: every write of the resource changes the version, so a changed row never keeps
/// its old ETag.
fn upkeep<S>(at: &str, column: Column, endpoint: &EndpointDef<S>, errors: &mut Vec<BuildError>) {
    let counts = matches!(column.ty, ColumnType::Integer | ColumnType::BigInt);
    let here = format!("{at} · {}", endpoint.kind().as_str());
    let mut problem = |message: String, fix: &str| errors.push(BuildError::new("KERVAN-E104", &here, message, fix));
    let name = column.name;
    match endpoint {
        EndpointDef::Update(e) if !counts && e.touch != Some(column) => problem(
            format!("version is {name}, but update does not touch it: an updated row would keep its old ETag."),
            "add `.touch(UPDATED_AT)` with the version column to update.",
        ),
        EndpointDef::Patch(e) if !counts && e.touch != Some(column) => problem(
            format!("version is {name}, but patch does not touch it: a patched row would keep its old ETag."),
            "add `.touch(UPDATED_AT)` with the version column to patch.",
        ),
        EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) if !counts && e.touch != Some(column) => problem(
            format!("version is {name}, but bulk_patch does not touch it: a patched row would keep its old ETag."),
            "add `.touch(UPDATED_AT)` with the version column to bulk_patch.",
        ),
        EndpointDef::Upsert(e) if !counts && e.timestamps.map(|(_, updated)| updated) != Some(column) => problem(
            format!("version is {name}, but upsert does not set it as its updated timestamp."),
            "add `.timestamps(CREATED_AT, UPDATED_AT)` with the version column as the second one to upsert.",
        ),
        EndpointDef::Upsert(_) if counts => problem(
            format!("version is the integer {name}, which upsert cannot add 1 to."),
            "use insert and update on this resource, or a timestamp version column.",
        ),
        _ => {}
    }
    let form = match endpoint {
        EndpointDef::Insert(e) => Some(&e.form),
        EndpointDef::Upsert(e) => Some(&e.form),
        EndpointDef::BulkInsert(e) => Some(&e.form),
        EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => Some(&e.form),
        EndpointDef::Update(e) => Some(&e.form),
        EndpointDef::Patch(e) => Some(&e.form),
        _ => None,
    };
    if counts && form.is_some_and(|f| f.fillable_columns().contains(&column)) {
        errors.push(BuildError::new(
            "KERVAN-E104",
            &here,
            format!("version is the integer {name}, but the form makes it fillable: a client could set it."),
            "remove the version column from fillable; Kervan adds 1 to it on every update and patch.",
        ));
    }
}
