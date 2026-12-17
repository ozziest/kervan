//! Startup checks of search: KERVAN-E045 to KERVAN-E052.

use super::route::Route;
use crate::endpoints::EndpointDef;
use crate::error::BuildError;
use crate::search::{SearchIndex, engine_ops};

/// Every search check over the built routes.
pub(crate) fn search<S: 'static>(routes: &[Route<S>], has_engine: bool) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let indexes = collect(routes, &mut errors);
    for index in &indexes {
        definition(index, &mut errors);
    }
    for route in routes {
        let Some(info) = &route.info else { continue };
        let at = format!("{} {}", route.method, route.path);
        let used: Vec<&SearchIndex> = match &route.endpoint {
            EndpointDef::Search(e) => vec![&e.index],
            other => other.search_sync().iter().collect(),
        };
        if !used.is_empty() && !has_engine {
            errors.push(BuildError::new(
                "KERVAN-E045",
                &at,
                "this endpoint uses a search index, but the app has no search engine.",
                "add `api.search_engine(OpenSearch::connect(url)?);` (or `MemoryEngine::new()` in tests).",
            ));
        }
        for index in &used {
            if index.table.name != info.table.name {
                errors.push(BuildError::new(
                    "KERVAN-E047",
                    &at,
                    format!(
                        "index `{}` is of table `{}`, this endpoint of `{}`.",
                        index.name, index.table.name, info.table.name
                    ),
                    "use the index defined on this endpoint's table.",
                ));
            }
        }
        if let EndpointDef::Search(e) = &route.endpoint {
            endpoint(&at, e, &mut errors);
        }
        // E046: a write to an indexed table says what it does with each of its indexes.
        if route.endpoint.invalidation().is_some() && route.endpoint.search_skip().is_none() {
            let synced = route.endpoint.search_sync();
            for index in indexes.iter().filter(|i| i.table.name == info.table.name) {
                if !synced.iter().any(|s| s.name == index.name) {
                    errors.push(BuildError::new(
                        "KERVAN-E046",
                        &at,
                        format!("`{}` has the search index `{}`, but this endpoint writes to it without syncing.", info.table.name, index.name),
                        format!("add .sync_search(&<{}>), or .skip_search_sync(\"<why>\") if the index may miss this change.", index.name),
                    ));
                }
            }
        }
        // E050: the index removes the rows the resource soft-deletes.
        if let Some(column) = info.soft_delete {
            for index in used {
                if index.soft_delete != Some(column) {
                    errors.push(BuildError::new(
                        "KERVAN-E050",
                        &at,
                        format!(
                            "the resource soft-deletes with `{}`, but index `{}` does not know it.",
                            column.name, index.name
                        ),
                        format!(
                            "add .soft_delete({}) to the SearchIndex, so deleted rows leave the index.",
                            column.name.to_uppercase()
                        ),
                    ));
                }
            }
        }
        // E049: a column a view hides is not sent to the engine unless allowed on purpose.
        if let Some(view) = route.endpoint.presenter().and_then(|p| p.view.as_ref()) {
            for index in indexes.iter().filter(|i| i.table.name == info.table.name) {
                for column in view
                    .hidden
                    .iter()
                    .chain(&view.secrets)
                    .filter(|c| index.stores(**c))
                {
                    if !index.allow_hidden.iter().any(|(c, _)| c == column) {
                        errors.push(BuildError::new(
                            "KERVAN-E049",
                            &at,
                            format!(
                                "`{}` is hidden by this endpoint's view, but index `{}` stores it.",
                                column.name, index.name
                            ),
                            format!(
                                "remove it from the index, or add .allow_hidden(&[({}, \"<why>\")]).",
                                column.name.to_uppercase()
                            ),
                        ));
                    }
                }
            }
        }
    }
    errors.sort_by(|a, b| (a.code, &a.at).cmp(&(b.code, &b.at)));
    errors.dedup_by(|a, b| a.code == b.code && a.at == b.at && a.message == b.message);
    errors
}

/// The indexes the routes use, once each. Two different definitions with one name are E047.
fn collect<S: 'static>(routes: &[Route<S>], errors: &mut Vec<BuildError>) -> Vec<SearchIndex> {
    let mut out: Vec<SearchIndex> = Vec::new();
    for route in routes {
        let used: Vec<SearchIndex> = match &route.endpoint {
            EndpointDef::Search(e) => vec![e.index],
            other => other.search_sync().to_vec(),
        };
        for index in used {
            match out.iter().find(|i| i.name == index.name) {
                None => out.push(index),
                Some(known) if !same(known, &index) => errors.push(BuildError::new(
                    "KERVAN-E047",
                    format!("search index {}", index.name),
                    "two different SearchIndex definitions have this name.",
                    "define each index once, as a const, and use that const everywhere.",
                )),
                Some(_) => {}
            }
        }
    }
    out
}

fn same(a: &SearchIndex, b: &SearchIndex) -> bool {
    a.name == b.name
        && a.table.name == b.table.name
        && a.fields == b.fields
        && a.keys == b.keys
        && a.soft_delete == b.soft_delete
        && a.exact == b.exact
        && a.weights == b.weights
}

/// E047: the definition itself.
fn definition(index: &SearchIndex, errors: &mut Vec<BuildError>) {
    let at = format!("search index {}", index.name);
    let mut problem = |message: String, fix: &str| errors.push(BuildError::new("KERVAN-E047", &at, message, fix));
    let name_ok = !index.name.is_empty()
        && index
            .name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !name_ok {
        problem(
            format!("the name `{}` is not lowercase letters, digits, `_` and `-`.", index.name),
            "rename it, e.g. \"posts\".",
        );
    }
    if index.fields.is_empty() {
        problem("the index has no fields to search.".into(), "add .fields(&[TITLE, ..]) with text columns.");
    }
    for column in index
        .fields
        .iter()
        .chain(index.keys)
        .chain(index.soft_delete.iter())
    {
        if !index.table.contains(column) {
            problem(
                format!("`{}` is not a column of `{}`.", column.qualified(), index.table.name),
                "use columns of the index's table.",
            );
        }
    }
    for column in index.fields {
        if !column.ty.is_text() && column.ty.enum_values().is_none() {
            problem(
                format!("field `{}` is {}, not text.", column.name, column.ty.label()),
                "fields are searched as text; put other columns in .keys(..).",
            );
        }
        if index.keys.contains(column) {
            problem(format!("`{}` is both a field and a key.", column.name), "list it in one of them.");
        }
    }
    for (i, (column, weight)) in index.weights.iter().enumerate() {
        if !index.fields.contains(column) {
            problem(
                format!("weight on `{}`, which is not a field.", column.name),
                "weights apply to .fields(..) only.",
            );
        }
        if !(1..=10).contains(weight) {
            problem(format!("weight {weight} on `{}` is not between 1 and 10.", column.name), "use 1 to 10.");
        }
        if index.weights[..i].iter().any(|(c, _)| c == column) {
            problem(format!("`{}` has two weights.", column.name), "list each field once.");
        }
    }
}

/// E048, E051 and E052: what a search endpoint asks of its index and its query string.
fn endpoint<S>(at: &str, e: &crate::endpoints::Search<S>, errors: &mut Vec<BuildError>) {
    let index = &e.index;
    let link = e.common.parents.last().and_then(|p| p.link);
    let scoped = e.common.scope.iter().map(|(column, _)| *column);
    for column in link.into_iter().chain(scoped) {
        if !index.keys.contains(&column) {
            errors.push(BuildError::new(
                "KERVAN-E048",
                at,
                format!("the endpoint filters on `{}`, but index `{}` does not keep it.", column.name, index.name),
                format!("add {} to the index's .keys(..), so the engine can filter on it.", column.name.to_uppercase()),
            ));
        }
    }
    for column in &e.highlight {
        if !index.fields.contains(column) {
            errors.push(BuildError::new(
                "KERVAN-E052",
                at,
                format!("`.highlight(..)` names `{}`, which is not a field of index `{}`.", column.name, index.name),
                "highlight only the index's .fields(..): other columns are not searched.",
            ));
        }
    }
    let rules = &e.query;
    if rules.with_trashed {
        errors.push(BuildError::new(
            "KERVAN-E051",
            at,
            "`trashed` (.with_trashed) is not available on a search endpoint.",
            "remove it; soft-deleted rows are not in the index.",
        ));
    }
    let sorted = rules
        .sort_by
        .iter()
        .chain(rules.default_sort.iter().map(|(column, _)| column));
    let mut seen: Vec<&str> = Vec::new();
    for column in sorted {
        if seen.contains(&column.name) {
            continue;
        }
        seen.push(column.name);
        if !index.keys.contains(column) {
            errors.push(BuildError::new(
                "KERVAN-E051",
                at,
                format!("`sort` on `{}`, but index `{}` does not keep it.", column.name, index.name),
                format!(
                    "add {} to the index's .keys(..), or remove it from .sortable(..) / .default_sort(..).",
                    column.name.to_uppercase()
                ),
            ));
        } else if !crate::search::sortable_on_engine(*column) {
            errors.push(BuildError::new(
                "KERVAN-E051",
                at,
                format!(
                    "`sort` on `{}` ({:?}): the engine's order of this type is not the database's.",
                    column.name, column.ty
                ),
                "sort on a number, a timestamp or a boolean key; text and decimal keys cannot be sorted by the engine.",
            ));
        }
    }
    let Some(filters) = &rules.filters else { return };
    for (relation, column, _) in &filters.related {
        errors.push(BuildError::new(
            "KERVAN-E051",
            at,
            format!(
                "`q` on `{}.{}` filters through a relation; the index has no related tables.",
                relation.name, column.name
            ),
            "remove the .filter_related(..); filter on the index's own keys.",
        ));
    }
    for (column, ops) in &filters.columns {
        if !index.keys.contains(column) {
            errors.push(BuildError::new(
                "KERVAN-E051",
                at,
                format!("`q` on `{}`, but index `{}` does not keep it.", column.name, index.name),
                format!("add {} to the index's .keys(..), or remove the .filter(..).", column.name.to_uppercase()),
            ));
            continue;
        }
        let allowed = engine_ops(*column);
        let refused: Vec<&str> = ops
            .iter()
            .filter(|op| !allowed.contains(op))
            .map(|op| op.label())
            .collect();
        if !refused.is_empty() {
            let can = if allowed.is_empty() {
                "none: the engine does not compare this type as the database does".to_string()
            } else {
                allowed
                    .iter()
                    .map(|op| op.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            errors.push(BuildError::new(
                "KERVAN-E051",
                at,
                format!(
                    "`q` on `{}` ({}) opens {} on a search endpoint.",
                    column.name,
                    column.ty.label(),
                    refused.join(", ")
                ),
                format!("allowed here: {can}."),
            ));
        }
    }
}
