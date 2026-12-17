//! Build-time checks (`Api::build()`). Each returns `BuildError`s; build reports all of them.

use crate::context::EndpointKind;
use crate::endpoints::EndpointDef;
use crate::error::BuildError;
use crate::form::Form;
use crate::i18n::Languages;
use crate::include::Include;
use crate::parents::Parent;
use crate::query::{FieldsRule, Op, QueryRules};
use crate::schema::{Column, ColumnType, Relation, RelationKind, Table};
use crate::view::View;

/// KERVAN-E001: the prefix is a path like `/api` or `/api/v1`: it starts with `/`, does not end
/// with one, and each segment is letters, digits, `_` or `-`.
pub(crate) fn prefix(prefix: &str) -> Option<BuildError> {
    let ok = prefix.strip_prefix('/').is_some_and(|rest| {
        rest.split('/').all(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
    });
    if ok {
        return None;
    }
    Some(BuildError::new(
        "KERVAN-E001",
        prefix,
        format!("prefix `{prefix}` is not a path like `/api` or `/api/v1`."),
        "start it with `/`, do not end it with one, and use letters, digits, `_` and `-` between the slashes.",
    ))
}

/// KERVAN-E003: resource paths are one URL segment of `a-z A-Z 0-9 _ -`.
pub(crate) fn resource_path(at: &str, path: &str) -> Option<BuildError> {
    let ok = !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ok {
        return None;
    }
    Some(BuildError::new(
        "KERVAN-E003",
        at,
        format!("resource path `{path}` must be a single URL segment (letters, digits, `_`, `-`)."),
        "write the segment without slashes or braces, e.g. `users`.",
    ))
}

/// Column-level checks of one endpoint.
pub(crate) fn endpoint<S>(at: &str, table: &Table, endpoint: &EndpointDef<S>) -> Vec<BuildError> {
    let mut errors = Vec::new();
    match endpoint {
        EndpointDef::Insert(e) => {
            form(at, table, &e.form, &mut errors);
            references(at, table, &e.references, &mut errors);
            super::nested_checks::nested(at, table, &e.form, &e.nested, &mut errors);
            if let Some(key) = e.key {
                super::nested_checks::endpoint_key(at, table, &e.form, key, &mut errors);
            }
            if let Some((created, updated)) = e.timestamps {
                timestamp_column(at, table, "timestamps", created, &mut errors);
                timestamp_column(at, table, "timestamps", updated, &mut errors);
            }
        }
        EndpointDef::Upsert(e) => {
            form(at, table, &e.form, &mut errors);
            references(at, table, &e.references, &mut errors);
            if let Some((created, updated)) = e.timestamps {
                timestamp_column(at, table, "timestamps", created, &mut errors);
                timestamp_column(at, table, "timestamps", updated, &mut errors);
            }
            conflict(at, table, e, &mut errors);
        }
        EndpointDef::BulkInsert(e) => {
            form(at, table, &e.form, &mut errors);
            references(at, table, &e.references, &mut errors);
            if let Some((created, updated)) = e.timestamps {
                timestamp_column(at, table, "timestamps", created, &mut errors);
                timestamp_column(at, table, "timestamps", updated, &mut errors);
            }
            errors.extend(bulk_limit(at, &e.limit));
        }
        EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => {
            form(at, table, &e.form, &mut errors);
            references(at, table, &e.references, &mut errors);
            if let Some(column) = e.touch {
                timestamp_column(at, table, "touch", column, &mut errors);
            }
            errors.extend(bulk_limit(at, &e.limit));
            let filtered = matches!(endpoint, EndpointDef::PatchWhere(_));
            errors.extend(filtered_rows(at, filtered, &e.select, &e.common.scope));
        }
        EndpointDef::BulkDelete(e) | EndpointDef::BulkForceDelete(e) | EndpointDef::DeleteWhere(e) => {
            errors.extend(bulk_limit(at, &e.limit));
            let filtered = matches!(endpoint, EndpointDef::DeleteWhere(_));
            errors.extend(filtered_rows(at, filtered, &e.select, &e.common.scope));
        }
        EndpointDef::Update(e) => {
            form(at, table, &e.form, &mut errors);
            references(at, table, &e.references, &mut errors);
            super::nested_checks::nested(at, table, &e.form, &e.nested, &mut errors);
            super::nested_checks::change_modes(at, &e.nested, &mut errors);
            if let Some(column) = e.touch {
                timestamp_column(at, table, "touch", column, &mut errors);
            }
        }
        EndpointDef::Patch(e) => {
            form(at, table, &e.form, &mut errors);
            references(at, table, &e.references, &mut errors);
            super::nested_checks::nested(at, table, &e.form, &e.nested, &mut errors);
            super::nested_checks::change_modes(at, &e.nested, &mut errors);
            if let Some(column) = e.touch {
                timestamp_column(at, table, "touch", column, &mut errors);
            }
        }
        EndpointDef::CursorPaginate(e) => cursor_order(at, table, &e.query, &mut errors),
        EndpointDef::Paginate(_)
        | EndpointDef::Search(_)
        | EndpointDef::ListAll(_)
        | EndpointDef::Show(_)
        | EndpointDef::Delete(_)
        | EndpointDef::ForceDelete(_)
        | EndpointDef::Custom(_) => {}
        EndpointDef::Link(e) => {
            if !(1..=1000).contains(&e.max_ids) {
                errors.push(BuildError::new(
                    "KERVAN-E091",
                    at,
                    format!("max_ids({}): it must be 1 to 1000.", e.max_ids),
                    ".max_ids(1..=1000).",
                ));
            }
        }
    }
    errors
}

/// Most items `.max_items(n)` may allow on a bulk endpoint.
pub(crate) const MAX_BULK_ITEMS: usize = 10_000;

/// KERVAN-E107: a bulk endpoint says how many items one request may carry: `.max_items(n)`, 1 to
/// 10 000, or `.unlimited("why")`, not both.
fn bulk_limit(at: &str, limit: &crate::endpoints::BulkLimit) -> Option<BuildError> {
    let (problem, fix) = match (limit.max_items, limit.unlimited) {
        (None, None) => (
            "a bulk endpoint does not say how many items one request may carry.".to_string(),
            "add .max_items(100) (any number from 1 to 10000), or .unlimited(\"why a request stays small\")."
                .to_string(),
        ),
        (Some(_), Some(_)) => {
            ("the bulk endpoint has both .max_items and .unlimited.".to_string(), "keep one of them.".to_string())
        }
        (Some(n), None) if !(1..=MAX_BULK_ITEMS).contains(&n) => (
            format!(".max_items({n}): it must be 1 to {MAX_BULK_ITEMS}."),
            format!(".max_items(1..={MAX_BULK_ITEMS}), or .unlimited(\"why\")."),
        ),
        (None, Some(reason)) if reason.trim().is_empty() => (
            ".unlimited(\"\") has no reason.".to_string(),
            "write why a request stays small: .unlimited(\"the importer sends at most one CSV page\").".to_string(),
        ),
        _ => return None,
    };
    Some(BuildError::new("KERVAN-E107", at, problem, fix))
}

/// KERVAN-E115: `.filter` / `.require_filter` on `bulk_patch` or `bulk_delete`, which take ids.
/// KERVAN-E116: `patch_where` / `delete_where` that a request without `?q=` would run on every row.
fn filtered_rows(
    at: &str,
    filtered: bool,
    rules: &crate::endpoints::WhereRules,
    scope: &[(Column, serde_json::Value)],
) -> Option<BuildError> {
    let opened = rules.query.filters.is_some() || rules.require_filter;
    if !filtered {
        return opened.then(|| {
            BuildError::new(
                "KERVAN-E115",
                at,
                "`.filter` or `.require_filter` on an endpoint that takes ids: the client sends the rows in `ids`.",
                "remove them, or use `patch_where()` / `delete_where()` to pick rows with `?q=`.",
            )
        });
    }
    let safe = (rules.require_filter && rules.query.filters.is_some()) || !scope.is_empty();
    (!safe).then(|| {
        BuildError::new(
            "KERVAN-E116",
            at,
            "a request without `?q=` would reach every row of the table.",
            "add `.filter(..)` with `.require_filter()`, or a `.where_eq(..)` that every request keeps.",
        )
    })
}

/// KERVAN-E080: a cursor_paginate endpoint without `.order([..])`.
/// KERVAN-E082: an order or sortable column a cursor cannot hold (JSON, binary).
fn cursor_order(at: &str, table: &Table, rules: &QueryRules, errors: &mut Vec<BuildError>) {
    if rules.default_sort.is_empty() {
        errors.push(BuildError::new(
            "KERVAN-E080",
            at,
            "cursor_paginate has no order; cursor pages need a fixed order.",
            format!(
                "add `.order([desc(CREATED_AT)])` (or any columns); {} is always added last.",
                table.primary_key.name
            ),
        ));
    }
    let columns = rules
        .default_sort
        .iter()
        .map(|(c, _)| ("order", *c))
        .chain(rules.sort_by.iter().map(|c| ("sortable", *c)));
    for (method, column) in columns {
        if matches!(column.ty, ColumnType::Json | ColumnType::Blob) {
            errors.push(BuildError::new(
                "KERVAN-E082",
                at,
                format!("{method}: {} is {:?}; a cursor cannot be built on it.", column.qualified(), column.ty),
                "order by columns of a comparable type (numbers, text, dates, times, UUIDs, booleans).",
            ));
        }
    }
}

/// KERVAN-E076: a password column of an auth (`AuthUsers.password`) in a `fillable` list. A
/// client would write the stored hash directly, past hashing and the password rules.
pub(crate) fn secrets(
    at: &str,
    endpoint: &EndpointDef<impl Send + Sync + 'static>,
    secrets: &[crate::schema::Column],
) -> Vec<BuildError> {
    let form = match endpoint {
        EndpointDef::Insert(e) => &e.form,
        EndpointDef::Upsert(e) => &e.form,
        EndpointDef::BulkInsert(e) => &e.form,
        EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.form,
        EndpointDef::Update(e) => &e.form,
        EndpointDef::Patch(e) => &e.form,
        _ => return Vec::new(),
    };
    form.fillable_columns()
        .iter()
        .filter(|c| secrets.contains(c))
        .map(|c| {
            BuildError::new(
                "KERVAN-E076",
                at,
                format!("{} is an auth's password column; it cannot be fillable.", c.qualified()),
                "remove it from fillable: passwords are set by the auth's register, password_reset and password_change routes.",
            )
        })
        .collect()
}

pub(super) fn form(at: &str, table: &Table, form: &Form, errors: &mut Vec<BuildError>) {
    for column in form.fillable_columns() {
        belongs(at, table, "fillable", *column, errors);
    }
    if form.fillable_columns().is_empty() {
        tracing::warn!(target: "kervan", at, "fillable is empty: this endpoint accepts no fields from the body");
    }
    let Some(rules) = form.rules() else { return };
    for (column, rule, problem) in rules.problems() {
        errors.push(BuildError::new(
            "KERVAN-E004",
            at,
            format!("validate: rule {rule} on {} cannot work: {problem}.", column.qualified()),
            "fix the rule's argument.",
        ));
    }
    for column in rules.read_columns() {
        belongs(at, table, "validate", column, errors);
    }
    for column in rules.columns() {
        if !table.contains(&column) {
            belongs(at, table, "validate", column, errors);
        } else if !form.fillable_columns().contains(&column) {
            errors.push(BuildError::new(
                "KERVAN-E011",
                at,
                format!(
                    "validation: a rule is set on {}, but it is not fillable, so the value would always be missing.",
                    column.qualified()
                ),
                format!("add {} to .fillable([..]) or remove its rule.", column.name),
            ));
        }
    }
}

/// KERVAN-E010 / KERVAN-E023: `check_references` takes `has_one` relations that start at this table.
fn references(at: &str, table: &Table, relations: &[Relation], errors: &mut Vec<BuildError>) {
    for relation in relations {
        if relation.kind != RelationKind::HasOne {
            errors.push(BuildError::new(
                "KERVAN-E023",
                at,
                format!(
                    "check_references: `{}` ({}) is has_many; only a has_one foreign key points at one row.",
                    relation.name,
                    relation.describe()
                ),
                "pass the has_one relation of this table's foreign key, e.g. Relation::has_one(\"author\", posts::USER_ID, users::ID).",
            ));
        } else {
            belongs(at, table, "check_references", relation.local, errors);
        }
    }
}

/// KERVAN-E010: the column must be one of the resource table's columns.
fn belongs(at: &str, table: &Table, what: &str, column: Column, errors: &mut Vec<BuildError>) {
    if !table.contains(&column) {
        errors.push(BuildError::new(
            "KERVAN-E010",
            at,
            format!("{what}: {} does not belong to table {}.", column.qualified(), table.name),
            format!("use a column of {} (crate::schema::{}::*).", table.name, table.name),
        ));
    }
}

/// KERVAN-E016: timestamps/touch columns must be `Timestamp` columns.
pub(super) fn timestamp_column(at: &str, table: &Table, what: &str, column: Column, errors: &mut Vec<BuildError>) {
    belongs(at, table, what, column, errors);
    if table.contains(&column) && column.ty != ColumnType::Timestamp {
        errors.push(BuildError::new(
            "KERVAN-E016",
            at,
            format!("{what}: {} is {}, not a timestamp.", column.qualified(), column.ty.label()),
            "use a TIMESTAMPTZ (Postgres) / TIMESTAMP (SQLite) column.",
        ));
    }
}

/// KERVAN-E010 / KERVAN-E017: the soft delete column belongs to the table and is a nullable timestamp.
pub(crate) fn soft_delete_column(at: &str, table: &Table, column: Option<Column>) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let Some(column) = column else { return errors };
    belongs(at, table, "soft_delete", column, &mut errors);
    if table.contains(&column) && (column.ty != ColumnType::Timestamp || !column.nullable) {
        errors.push(BuildError::new(
            "KERVAN-E017",
            at,
            format!(
                "soft_delete: {} must be a nullable timestamp, but it is {}{}.",
                column.qualified(),
                column.ty.label(),
                if column.nullable { "" } else { " NOT NULL" }
            ),
            "add a `deleted_at TIMESTAMPTZ NULL` (Postgres) / `deleted_at TIMESTAMP NULL` (SQLite) column, then `kervan schema pull`.",
        ));
    }
    errors
}

/// KERVAN-E044: an enum column's type name and values are safe to use. The type name goes into
/// SQL as `$1::"type_name"` on PostgreSQL, so only a plain lowercase name is allowed (and one is
/// needed there); a value must be printable text, so generated code and messages show it as is.
pub(crate) fn enum_columns(at: &str, table: &Table, postgres: bool) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for column in table.columns {
        let ColumnType::Enum(crate::schema::EnumType { type_name, values }) = column.ty else { continue };
        let mut problem = |message: String| {
            errors.push(BuildError::new(
                "KERVAN-E044",
                at,
                message,
                "run `kervan schema pull` again; if the type itself has such a name or value, rename it in the database.",
            ));
        };
        if !type_name.is_empty() && !plain_name(type_name) {
            problem(format!(
                "{}: enum type name {type_name:?} must be lowercase letters, digits and _ (at most 63).",
                column.qualified()
            ));
        }
        if postgres && type_name.is_empty() {
            problem(format!("{}: an enum column on PostgreSQL needs its type name (`type_name`).", column.qualified()));
        }
        if values.is_empty() {
            problem(format!("{}: an enum column needs at least one value.", column.qualified()));
        }
        if let Some(bad) = values.iter().find(|v| v.chars().any(char::is_control)) {
            problem(format!("{}: enum value {bad:?} has a control character.", column.qualified()));
        }
    }
    errors
}

fn plain_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 63
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// KERVAN-E013: an endpoint that only makes sense with soft delete, on a resource without it.
pub(crate) fn needs_soft_delete(at: &str, kind: EndpointKind, soft_delete: Option<Column>) -> Option<BuildError> {
    let (name, plain) = match kind {
        EndpointKind::ForceDelete => ("force_delete", "delete"),
        EndpointKind::BulkForceDelete => ("bulk_force_delete", "bulk_delete"),
        _ => return None,
    };
    if soft_delete.is_some() {
        return None;
    }
    Some(BuildError::new(
        "KERVAN-E013",
        at,
        format!("{name} needs soft delete, but this resource has none: `{plain}` already deletes the rows."),
        format!("add `.soft_delete(DELETED_AT)` to the resource, or remove {name}."),
    ))
}

/// KERVAN-E018 / KERVAN-E010 / KERVAN-E017: each `.under(..)` level is complete and its columns fit.
pub(crate) fn parents(
    at: &str,
    table: &Table,
    parents: &[Parent],
    id_param: &str,
    through: Option<Relation>,
) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let mut params: Vec<&str> = vec![id_param];
    for (i, parent) in parents.iter().enumerate() {
        let level = format!("under(Parent::new(\"{}\", {}))", parent.segment, parent.key.qualified());
        let incomplete = |what: &str, fix: String| BuildError::new("KERVAN-E018", at, format!("{level}: {what}"), fix);
        let segment_ok = !parent.segment.is_empty()
            && parent
                .segment
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !segment_ok {
            errors.push(incomplete(
                "the segment must be one URL segment (letters, digits, `_`, `-`).",
                "e.g. \"users\".".into(),
            ));
        }
        match parent.param {
            None => errors.push(incomplete(
                "no path parameter name.",
                format!("add .param(\"{}_id\") (any name you choose).", parent.segment),
            )),
            Some(param) if param.is_empty() || !param.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => errors
                .push(incomplete(
                    &format!("param `{param}` must be letters, digits and `_`."),
                    "e.g. .param(\"user_id\").".into(),
                )),
            Some(param) if params.contains(&param) => errors.push(incomplete(
                &format!("param `{param}` is used twice in this path."),
                "give every level (and Resource::id_param) its own name.".into(),
            )),
            Some(param) => params.push(param),
        }
        // The link column lives in the next level: the next parent's table, or the resource's.
        // A `through` resource: the last link is a column of the pivot table.
        let last = through
            .and_then(|r| r.pivot)
            .map_or(table.name, |p| p.table());
        let next_table = parents.get(i + 1).map(|p| p.key.table).unwrap_or(last);
        match parent.link {
            None => errors.push(incomplete(
                "no link column.",
                format!("add .link(<{next_table} column that holds {}>).", parent.key.qualified()),
            )),
            Some(link) if link.table != next_table => errors.push(BuildError::new(
                "KERVAN-E010",
                at,
                format!("{level}: link {} does not belong to table {next_table}.", link.qualified()),
                format!("use the {next_table} column that holds {}.", parent.key.qualified()),
            )),
            Some(_) => {}
        }
        if let Some(column) = parent.soft_delete {
            let fits = column.table == parent.key.table && column.ty == ColumnType::Timestamp && column.nullable;
            if !fits {
                errors.push(BuildError::new(
                    "KERVAN-E017",
                    at,
                    format!(
                        "{level}: soft_delete {} must be a nullable timestamp of {}.",
                        column.qualified(),
                        parent.key.table
                    ),
                    format!("use {}'s deleted_at column.", parent.key.table),
                ));
            }
        }
    }
    errors
}

/// KERVAN-E019: in a nested resource the URL decides the link column, so a write endpoint must not
/// accept it from the body (it would be overwritten on insert and could move a row to another
/// parent on update).
pub(crate) fn link_not_writable<S>(at: &str, endpoint: &EndpointDef<S>, parents: &[Parent]) -> Option<BuildError> {
    let parent = parents.last()?;
    let link = parent.link?;
    let form = match endpoint {
        EndpointDef::Insert(e) => &e.form,
        EndpointDef::Upsert(e) => &e.form,
        EndpointDef::BulkInsert(e) => &e.form,
        EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.form,
        EndpointDef::Update(e) => &e.form,
        EndpointDef::Patch(e) => &e.form,
        _ => return None,
    };
    let writable = |column: Column| {
        form.fillable_columns().contains(&column)
            || form
                .rules()
                .is_some_and(|r| r.columns().any(|c| c == column))
    };
    if writable(link) {
        return Some(BuildError::new(
            "KERVAN-E019",
            at,
            format!(
                "{} is the parent link of this nested resource; the URL sets it, so it must not be fillable or validated.",
                link.qualified()
            ),
            format!(
                "remove {} from .fillable([..]) and its rules (the nested resource has its own endpoint lines).",
                link.name
            ),
        ));
    }
    let eq = parent.link_fixed().find(|eq| writable(eq.column))?;
    Some(BuildError::new(
        "KERVAN-E019",
        at,
        format!(
            "{} is a fixed condition of the parent relation ({}); Kervan sets it, so it must not be fillable or validated.",
            eq.column.qualified(),
            eq.describe()
        ),
        format!("remove {} from .fillable([..]) and its rules.", eq.column.name),
    ))
}

/// KERVAN-E021 / KERVAN-E010: a view describes the resource's table, and hides its columns.
pub(crate) fn view(at: &str, table: &Table, view: Option<&View>) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let Some(view) = view else { return errors };
    if view.table.name != table.name {
        errors.push(BuildError::new(
            "KERVAN-E021",
            at,
            format!("view: the view is for table {}, but this resource publishes {}.", view.table.name, table.name),
            format!("use a View::new(&{}::TABLE) view here.", table.name),
        ));
        return errors;
    }
    for column in &view.hidden {
        belongs(at, table, "view.hide", *column, &mut errors);
    }
    errors.extend(super::doc_checks::documented_fields(at, table, view));
    errors
}

/// Query features of a reading endpoint: their columns belong to the table, their operators fit
/// the column types and the backend, related filters use relations of this table.
pub(crate) fn query_rules(
    at: &str,
    table: &Table,
    rules: &QueryRules,
    soft_delete: Option<Column>,
    sqlite: bool,
) -> Vec<BuildError> {
    let mut errors = Vec::new();
    if let FieldsRule::List(list) = &rules.fields {
        list.iter()
            .for_each(|c| belongs(at, table, "fields", *c, &mut errors));
    }
    rules
        .sort_by
        .iter()
        .for_each(|c| belongs(at, table, "sortable", *c, &mut errors));
    rules
        .default_sort
        .iter()
        .for_each(|(c, _)| belongs(at, table, "default_sort", *c, &mut errors));
    if rules.with_trashed && soft_delete.is_none() {
        errors.push(BuildError::new(
            "KERVAN-E013",
            at,
            "with_trashed needs soft delete, but this resource has none.",
            "add `.soft_delete(DELETED_AT)` to the resource, or remove with_trashed.",
        ));
    }
    if let Some(filters) = &rules.filters {
        for (column, ops) in &filters.columns {
            belongs(at, table, "filter", *column, &mut errors);
            filter_ops(at, &column.qualified(), *column, ops, sqlite, &mut errors);
        }
        for (relation, column, ops) in &filters.related {
            let name = format!("{}.{}", relation.name, column.name);
            if relation.kind.is_many() && relation.remote.table == table.name {
                errors.push(BuildError::new(
                    "KERVAN-E022",
                    at,
                    format!(
                        "filter_related: `{}` ({}) leads back to {}; a has_many / through filter on the same table is not supported.",
                        relation.name,
                        relation.describe(),
                        table.name
                    ),
                    "filter in a before_query hook, or open a resource on the other side of the link.",
                ));
                continue;
            }
            if relation.local.table != table.name || relation.name == table.name {
                errors.push(BuildError::new(
                    "KERVAN-E020",
                    at,
                    format!(
                        "filter_related: relation `{}` ({}) must start at {} and be named differently from it.",
                        relation.name,
                        relation.describe(),
                        table.name
                    ),
                    format!("use a relation whose first column is a {} column.", table.name),
                ));
                continue;
            }
            if column.table != relation.remote.table {
                errors.push(BuildError::new(
                    "KERVAN-E010",
                    at,
                    format!(
                        "filter_related: {} is not a column of {} (relation `{}`).",
                        column.qualified(),
                        relation.remote.table,
                        relation.name
                    ),
                    format!("use a {} column.", relation.remote.table),
                ));
                continue;
            }
            filter_ops(at, &name, *column, ops, sqlite, &mut errors);
        }
    }
    errors
}

/// KERVAN-E012 (LIKE on a non-string column), KERVAN-E014 (ILIKE on SQLite), KERVAN-E015
/// (ordering comparisons on SQLite NUMERIC, which compares text).
fn filter_ops(at: &str, name: &str, column: Column, ops: &[Op], sqlite: bool, errors: &mut Vec<BuildError>) {
    for op in ops {
        if op.is_like() && !column.ty.is_text() {
            errors.push(BuildError::new(
                "KERVAN-E012",
                at,
                format!(
                    "filter: {} is only allowed on string columns, but {name} is {}.",
                    op.label(),
                    column.ty.label()
                ),
                format!("remove {} from {name}, or use Ops::COMPARE.", op.label()),
            ));
        }
        if op.is_case_insensitive() && sqlite {
            errors.push(BuildError::new(
                "KERVAN-E014",
                at,
                format!("filter: {} on {name} is not available on SQLite.", op.label()),
                "use Op::Like on SQLite (it is case-insensitive for ASCII there).",
            ));
        }
        if op.is_ordering() && sqlite && column.ty == ColumnType::Numeric {
            errors.push(BuildError::new(
                "KERVAN-E015",
                at,
                format!("filter: {} on {name} would compare NUMERIC as text on SQLite.", op.label()),
                "allow only Ops::EQUALITY / Ops::SET on this column with SQLite.",
            ));
        }
    }
}

/// Includes of one level: each relation starts at `parent`, its view is of the related table,
/// its columns belong there, and no name is used twice. Recurses into children.
pub(crate) fn includes(at: &str, parent: &Table, includes: &[Include]) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for include in includes {
        let relation = include.relation;
        let here = format!("{at} · include {}", relation.name);
        if names.contains(&relation.name) {
            errors.push(BuildError::new(
                "KERVAN-E020",
                &here,
                format!("include: `{}` is included twice at the same level.", relation.name),
                "remove one of the .include(..) calls.",
            ));
        }
        names.push(relation.name);
        if relation.local.table != parent.name {
            errors.push(BuildError::new(
                "KERVAN-E020",
                &here,
                format!(
                    "include: relation `{}` ({}) does not start at {}.",
                    relation.name,
                    relation.describe(),
                    parent.name
                ),
                format!("use a relation whose first column is a {} column.", parent.name),
            ));
            continue;
        }
        let table = include.view.table;
        if table.name != relation.remote.table {
            errors.push(BuildError::new(
                "KERVAN-E021",
                &here,
                format!(
                    "include: the view is for {}, but `{}` points at {}.",
                    table.name, relation.name, relation.remote.table
                ),
                format!("use a View::new(&{}::TABLE) view.", relation.remote.table),
            ));
            continue;
        }
        errors.extend(view(&here, table, Some(&include.view)));
        for column in include.fields.iter().flatten() {
            belongs(&here, table, "include.fields", *column, &mut errors);
        }
        for (column, _) in &include.order {
            belongs(&here, table, "include.order_by", *column, &mut errors);
        }
        errors.extend(soft_delete_column(&here, table, include.soft_delete));
        errors.extend(include_limit(&here, include));
        errors.extend(include_pivot(&here, include));
        errors.extend(where_eq_fits("KERVAN-E053", &here, table, &include.scope));
        errors.extend(self::includes(at, table, &include.children));
    }
    errors
}

/// Most rows a has_many include may send per parent with `.limit(n)`.
const MAX_INCLUDE_LIMIT: u64 = 1000;

/// KERVAN-E054: a has_many include says how many rows a parent gets (`.limit(n)`, 1 to 1000, or
/// `.unlimited("why")`, not both); a has_one include has neither.
fn include_limit(at: &str, include: &Include) -> Option<BuildError> {
    let name = include.relation.name;
    let many = include.relation.kind.is_many();
    let (problem, fix) = match (many, include.limit, include.unlimited) {
        (false, None, None) => return None,
        (false, _, _) => (
            format!("include: `{name}` is has_one (one row per parent), but has .limit or .unlimited."),
            "remove .limit(..) / .unlimited(..).".to_string(),
        ),
        (true, None, None) => (
            format!(
                "include: `{name}` is a list (has_many or through), and nothing says how many rows one parent may get."
            ),
            "use .include_spec(Include::new(..).limit(20)) (the first 20 in order_by order), or \
             .unlimited(\"why the list stays small\")."
                .to_string(),
        ),
        (true, Some(_), Some(_)) => {
            (format!("include: `{name}` has both .limit and .unlimited."), "keep one of them.".to_string())
        }
        (true, Some(n), None) if !(1..=MAX_INCLUDE_LIMIT).contains(&n) => (
            format!("include: `{name}` has .limit({n}); it must be 1 to {MAX_INCLUDE_LIMIT}."),
            format!(".limit(1..={MAX_INCLUDE_LIMIT}), or .unlimited(\"why\") for every row."),
        ),
        (true, _, Some(reason)) if reason.trim().is_empty() => (
            format!("include: `{name}` has .unlimited(\"\") with no reason."),
            "write why the list stays small: .unlimited(\"a post has at most 5 tags\").".to_string(),
        ),
        (true, _, _) => return None,
    };
    Some(BuildError::new("KERVAN-E054", at, problem, fix))
}

/// KERVAN-E090: `.pivot([..])` only on a through include, only with columns of its pivot table.
fn include_pivot(at: &str, include: &Include) -> Vec<BuildError> {
    let name = include.relation.name;
    let Some(pivot) = include.relation.pivot else {
        if include.pivot.is_empty() {
            return Vec::new();
        }
        return vec![BuildError::new(
            "KERVAN-E090",
            at,
            format!("include: `{name}` has .pivot(..), but it is not a through relation (it has no pivot table)."),
            "remove .pivot(..), or use a Relation::through(..) relation.",
        )];
    };
    include
        .pivot
        .iter()
        .filter(|c| c.table != pivot.table())
        .map(|c| {
            BuildError::new(
                "KERVAN-E090",
                at,
                format!(
                    "include: .pivot(..) of `{name}` names {}, which is not a column of {}.",
                    c.qualified(),
                    pivot.table()
                ),
                format!("use columns of {} (crate::schema::{}::*).", pivot.table(), pivot.table()),
            )
        })
        .collect()
}

/// KERVAN-E091: a resource opened with `.through(relation)` and its endpoints.
pub(crate) fn through(
    at: &str,
    table: &Table,
    through: Option<Relation>,
    parents: &[Parent],
    kinds: &[EndpointKind],
) -> Vec<BuildError> {
    let error = |problem: String, fix: &str| BuildError::new("KERVAN-E091", at, problem, fix);
    let links = kinds
        .iter()
        .filter(|k| matches!(k, EndpointKind::Attach | EndpointKind::Detach | EndpointKind::Sync));
    let Some(relation) = through else {
        return links
            .map(|k| {
                error(
                    format!("{}: links rows over a pivot table, but the resource has no .through(..).", k.as_str()),
                    "add .through(RELATION) with a Relation::through(..) that ends at this table, or remove it.",
                )
            })
            .collect();
    };
    let mut errors = Vec::new();
    let Some(pivot) = relation.pivot else {
        errors.push(error(
            format!("through: `{}` ({}) is not a through relation.", relation.name, relation.describe()),
            "pass a Relation::through(..) relation.",
        ));
        return errors;
    };
    if relation.remote.table != table.name {
        errors.push(error(
            format!("through: `{}` ({}) does not end at {}.", relation.name, relation.describe(), table.name),
            "use the relation from the parent's table to this one.",
        ));
    }
    match parents.last() {
        None => errors.push(error(
            "through: the links belong to a parent, but the resource has no .under(..).".to_string(),
            "add .under(Parent::new(..).param(..).link(<the pivot column that holds the parent's key>)).",
        )),
        Some(parent) if parent.key != relation.local || parent.link.is_some_and(|l| l != pivot.local) => {
            errors.push(error(
                format!(
                    "through: the last parent must be {} linked by {} (relation `{}`).",
                    relation.local.qualified(),
                    pivot.local.qualified(),
                    relation.name
                ),
                "Parent::new(.., <the relation's first column>).link(<the pivot column that holds it>), or Parent::from_relation(RELATION, ..).",
            ))
        }
        Some(_) => {}
    }
    for kind in kinds {
        let reads_or_links = matches!(
            kind,
            EndpointKind::Paginate
                | EndpointKind::CursorPaginate
                | EndpointKind::ListAll
                | EndpointKind::Show
                | EndpointKind::Attach
                | EndpointKind::Detach
                | EndpointKind::Sync
                | EndpointKind::Custom
        );
        if !reads_or_links {
            errors.push(error(
                format!(
                    "{}: a .through(..) resource reads the linked {} and writes links; it does not change {} rows.",
                    kind.as_str(),
                    table.name,
                    table.name
                ),
                "open this endpoint on a resource of the table without .through(..).",
            ));
        }
    }
    errors
}

/// KERVAN-E003: a custom route path starts with `/` and has only path characters (`{param}` allowed).
pub(crate) fn custom_path(at: &str, path: &str) -> Option<BuildError> {
    let ok = path.starts_with('/')
        && !path.contains("//")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | '{' | '}'));
    if ok {
        return None;
    }
    Some(BuildError::new(
        "KERVAN-E003",
        at,
        format!(
            "custom route path `{path}` must start with `/` and use letters, digits, `_`, `-`, `.`, `/` and `{{param}}`."
        ),
        "e.g. route::get(\"/stats\") or route::post(\"/{id}/activate\").",
    ))
}

/// KERVAN-E060: a language other than English has a translation hook, and the default is in
/// the list.
pub(crate) fn languages(at: &str, languages: &Languages, translates: bool) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let others: Vec<&str> = languages
        .supported
        .iter()
        .copied()
        .filter(|tag| {
            !tag.split('-')
                .next()
                .unwrap_or(tag)
                .eq_ignore_ascii_case("en")
        })
        .collect();
    if !translates && !others.is_empty() {
        errors.push(BuildError::new(
            "KERVAN-E060",
            at,
            format!("languages: `{}` listed, but Kervan writes its messages in English only.", others.join("`, `")),
            "add `api.translate(|code, params, language| ..)`, or list only English.",
        ));
    }
    if !languages.supported.contains(&languages.default) {
        errors.push(BuildError::new(
            "KERVAN-E060",
            at,
            format!("languages: the default `{}` is not in the supported list.", languages.default),
            "add it to the list, or pick a default from the list.",
        ));
    }
    errors
}

/// KERVAN-E035: a custom route was published but `.handler(..)` was never called.
pub(crate) fn has_handler<S: Send + Sync + 'static>(
    at: &str,
    route: &crate::route::CustomRoute<S>,
) -> Option<BuildError> {
    if route.has_handler {
        return None;
    }
    Some(BuildError::new(
        "KERVAN-E035",
        at,
        "this custom route has no handler, so it would answer nothing.",
        "finish the statement with `.handler(your_fn)`: `api.route(route::get(\"/health\")).handler(health);`",
    ))
}

/// KERVAN-E024 (an endpoint's) / KERVAN-E053 (an include's): every `.where_eq(column, value)`
/// names a column of the table and a value of the column's type, so the condition can never fail
/// at request time.
pub(crate) fn scope(at: &str, table: &'static Table, scope: &[(Column, serde_json::Value)]) -> Vec<BuildError> {
    where_eq_fits("KERVAN-E024", at, table, scope)
}

fn where_eq_fits(
    code: &'static str,
    at: &str,
    table: &'static Table,
    scope: &[(Column, serde_json::Value)],
) -> Vec<BuildError> {
    scope
        .iter()
        .filter_map(|(column, value)| {
            let mut query = crate::query::SelectQuery::new(table);
            query
                .where_eq(*column, value.clone())
                .err()
                .map(|_| {
                    BuildError::new(
                        code,
                        at,
                        format!(
                            "`.where_eq({}, {value})` does not fit table `{}`: the column must belong to it and the value must have the column's type ({:?}).",
                            column.qualified(),
                            table.name,
                            column.ty
                        ),
                        "use a column const of this table and a value of its type, e.g. `.where_eq(PUBLISHED, true)`.",
                    )
                })
        })
        .collect()
}

/// KERVAN-E036: an upsert names the columns that find the existing row, and the client may send
/// them (they are fillable).
fn conflict<S>(at: &str, table: &Table, e: &crate::endpoints::Upsert<S>, errors: &mut Vec<BuildError>) {
    if e.conflict.is_empty() {
        errors.push(BuildError::new(
            "KERVAN-E036",
            at,
            "upsert does not say which columns find the existing row.",
            "add `.conflict_on([EMAIL])`: columns with a unique index or constraint in the database.",
        ));
        return;
    }
    let fillable = e.form.fillable_columns();
    for column in &e.conflict {
        belongs(at, table, "conflict_on", *column, errors);
        if column.table == table.name && !fillable.contains(column) {
            errors.push(BuildError::new(
                "KERVAN-E036",
                at,
                format!("conflict column {} is not fillable, so no request could send it.", column.name),
                format!("add {} to .fillable([..]).", column.name),
            ));
        }
    }
}

/// KERVAN-E037: upsert on a soft-deleted or nested resource. The conflict columns find any row of
/// the table: a soft-deleted row would be updated while staying deleted, and a row of another
/// parent would be updated through this parent's URL.
pub(crate) fn upsert_resource<S>(
    at: &str,
    endpoint: &EndpointDef<S>,
    soft_delete: Option<Column>,
    parents: &[Parent],
) -> Option<BuildError> {
    if !matches!(endpoint, EndpointDef::Upsert(_)) {
        return None;
    }
    let reason = match (soft_delete.is_some(), !parents.is_empty()) {
        (true, _) => {
            "the resource has soft_delete: the existing row could be a deleted one, and it would be updated but stay deleted."
        }
        (_, true) => {
            "the resource is nested: the existing row could belong to another parent, and it would be updated through this URL."
        }
        _ => return None,
    };
    Some(BuildError::new(
        "KERVAN-E037",
        at,
        format!("upsert is not available here: {reason}"),
        "publish upsert on a top-level resource without soft_delete, or use insert and update.",
    ))
}

/// KERVAN-E040: `.cache(..)` needs `Api::cache_store` (with a key secret), and a ttl of at
/// least one second.
pub(crate) fn cache(
    at: &str,
    cache: Option<&crate::cache::Cache>,
    store: Option<&crate::cache::CacheStore>,
) -> Option<BuildError> {
    let cache = cache?;
    let (problem, fix) = if store.is_none() {
        ("this endpoint has .cache(..), but the app has no cache store.", "add `api.cache_store(MemoryStore::new());`.")
    } else if store.is_some_and(|s| s.secret().is_none()) {
        (
            "the cache store has no key secret, so cached keys could not be hashed.",
            "add `.key_secret(&kervan::env::required(\"KERVAN_REDIS_SECRET\")?)?` to the RedisStore.",
        )
    } else if cache.ttl.is_zero() {
        ("Cache::ttl(0) keeps nothing.", "give a ttl of at least 1 second, or remove .cache(..).")
    } else {
        return None;
    };
    Some(BuildError::new("KERVAN-E040", at, problem, fix))
}

/// KERVAN-E055: a cached endpoint has a scope: the app's default (`Api::cache_scopes`) or one
/// of the app's others.
pub(crate) fn cache_scope(
    at: &str,
    cache: Option<&crate::cache::Cache>,
    scopes: &[crate::cache::CacheScope],
) -> Option<BuildError> {
    let cache = cache?;
    if scopes.is_empty() {
        return Some(BuildError::new(
            "KERVAN-E055",
            at,
            "this endpoint has .cache(..), but the app has no cache scopes: nothing says who shares an entry.",
            "add `api.cache_scopes(DEFAULT, [OTHERS..])` with `const` CacheScope values, e.g. \
             `CacheScope::new(\"per_user\").cookie(\"session\")`.",
        ));
    }
    let scope = cache.scope?;
    if scopes.iter().any(|s| s.name == scope.name) {
        return None;
    }
    Some(BuildError::new(
        "KERVAN-E055",
        at,
        format!("the cache scope `{}` is not one of the app's cache scopes.", scope.name),
        "add it to `api.cache_scopes(default, [..])`.",
    ))
}

/// KERVAN-E055: the app's cache scopes have unique names and valid header and cookie names.
pub(crate) fn cache_scopes(scopes: &[crate::cache::CacheScope]) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for (i, scope) in scopes.iter().enumerate() {
        let at = format!("cache scope {}", scope.name);
        if scopes[..i].iter().any(|s| s.name == scope.name) {
            errors.push(BuildError::new(
                "KERVAN-E055",
                &at,
                format!("`{}` is listed twice, or two scopes share the name.", scope.name),
                "give every scope its own name and list it once.",
            ));
        }
        if scope.name.is_empty() {
            errors.push(BuildError::new("KERVAN-E055", &at, "a cache scope has an empty name.", "name it."));
        }
        for problem in scope.bad_names() {
            errors.push(BuildError::new(
                "KERVAN-E055",
                &at,
                problem,
                "use header and cookie names as they are sent (letters, digits, `-` and `_`), and name every .from(..).",
            ));
        }
    }
    errors
}

/// KERVAN-E043: every endpoint that writes to a table read by a tagged cache says what it does
/// with the cache. `.invalidate_cache()` without a store is `KERVAN-E040`.
pub(crate) fn invalidation<S: 'static>(routes: &[super::route::Route<S>], has_store: bool) -> Vec<BuildError> {
    use crate::endpoints::Invalidation;
    let mut cached: Vec<&'static str> = Vec::new();
    for route in routes {
        if let (Some(cache), Some(info)) = (route.endpoint.cache(), &route.info)
            && cache.tagged
        {
            cached.extend(route.endpoint.tables_read(info));
        }
    }
    let mut errors = Vec::new();
    for route in routes {
        let (Some(invalidation), Some(info)) = (route.endpoint.invalidation(), &route.info) else {
            continue;
        };
        let at = format!("{} {}", route.method, route.path);
        let table = route.endpoint.table_written(info);
        match invalidation {
            Invalidation::Unset if cached.contains(&table) => errors.push(BuildError::new(
                "KERVAN-E043",
                &at,
                format!("`{table}` has a tagged cache, but this endpoint writes to it without invalidating."),
                "add .invalidate_cache(), or .skip_cache_invalidation(\"<why>\") if stale data is acceptable.",
            )),
            Invalidation::Clear if !has_store => errors.push(BuildError::new(
                "KERVAN-E040",
                &at,
                "this endpoint has .invalidate_cache(), but the app has no cache store.",
                "add `api.cache_store(MemoryStore::new());`.",
            )),
            _ => {}
        }
    }
    errors
}
