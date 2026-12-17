//! paginate, search, list_all and show.

use serde_json::{Value, json};

use super::operation::Op;
use super::params::{self, Pages};
use super::registry::Components;
use super::responses::{Errors, json_body};
use super::schema;
use crate::endpoints::{CursorPaginate, ListAll, Paginate, Search, Show};
use crate::query::{Order, QueryRules};

pub(crate) fn paginate<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &Paginate<S>, row: Value) {
    let pages =
        if e.per_page.min == e.per_page.max { Pages::Fixed(e.per_page.default) } else { Pages::Choice(e.per_page) };
    common(op, components, errors, &e.query, pages, true);
    let pagination = if e.count {
        components.add("Pagination", schema::pagination(true))
    } else {
        op.line("No total is counted: `pagination.hasNext` says whether another page exists.");
        components.add("PaginationWithoutTotal", schema::pagination(false))
    };
    let page = json!({
        "type": "object",
        "properties": { "data": { "type": "array", "items": row }, "pagination": pagination },
        "required": ["data", "pagination"],
    });
    op.respond("200", json_body("A page of rows.", page));
}

pub(crate) fn cursor_paginate<S>(
    op: &mut Op<'_>,
    components: &mut Components,
    errors: &Errors,
    e: &CursorPaginate<S>,
    row: Value,
) {
    common(op, components, errors, &e.query, Pages::Cursor(e.per_page), true);
    op.line(
        "Cursor pages: send `pagination.next` as `after` for the next page and `pagination.previous` \
         as `before` for the one before; `last=true` opens the last page. A cursor belongs to the \
         order it was made in: with another `sort`, or once it is damaged, it is a 400 \
         (`page.cursor`); start again from the first page.",
    );
    let pagination = components.add("CursorPagination", schema::cursor_pagination());
    let page = json!({
        "type": "object",
        "properties": { "data": { "type": "array", "items": row }, "pagination": pagination },
        "required": ["data", "pagination"],
    });
    op.respond("200", json_body("A page of rows.", page));
}

pub(crate) fn search<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &Search<S>, row: Value) {
    let pages =
        if e.per_page.min == e.per_page.max { Pages::Fixed(e.per_page.default) } else { Pages::Choice(e.per_page) };
    let mut params = params::query(components, &op.name, op.info.table, &e.query, pages);
    // The engine sorts: relevance is the default and breaks ties, before the primary key.
    let default = params::order_text(&e.query.default_sort);
    for param in params.iter_mut().filter(|p| p["name"] == "sort") {
        param["description"] = json!(format!(
            "Comma-separated; `-` descending, `+` or nothing ascending, each column once. Default: {}. \
             Ties are ordered by relevance, then by {}. Rows without a value come last.",
            default.as_deref().unwrap_or("relevance, best match first"),
            op.info.table.primary_key.name
        ));
    }
    op.params(params);
    op.params(vec![json!({
        "name": "text",
        "in": "query",
        "required": true,
        "description": "Words to search for (plain text, not a query language).",
        "schema": { "type": "string", "minLength": 1, "maxLength": crate::search::MAX_TEXT },
    })]);
    let typos = if e.index.exact { "Words must match as written (case aside)." } else { "Small typos still match." };
    op.line(format!(
        "Rows whose {} contain every word of `text`, {}. {typos} The search index is \
         updated shortly after each write, so a change may take a moment to show up.",
        e.index
            .fields
            .iter()
            .map(|c| format!("`{}`", c.name))
            .collect::<Vec<_>>()
            .join(", "),
        match params::order_text(&e.query.default_sort) {
            None => "best match first".to_string(),
            Some(order) => format!("ordered by {order}, then best match first"),
        }
    ));
    if op.info.soft_delete.is_some() {
        op.line("Soft-deleted rows are never returned.");
    }
    let row = if e.highlight.is_empty() {
        row
    } else {
        let names: Vec<&str> = e.highlight.iter().map(|c| c.name).collect();
        op.line(format!(
            "Each row has `_highlight`: for {}, when the returned value has a matching word, up to {} \
             fragments of it, each a list of parts (`{{\"text\": .., \"match\": true}}` marks a match). \
             Plain text, never HTML.",
            names
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", "),
            crate::search::highlight::MAX_FRAGMENTS,
        ));
        let fragment = json!({
            "type": "array",
            "items": {
                "type": "object",
                "properties": { "text": { "type": "string" }, "match": { "type": "boolean" } },
                "required": ["text"],
            },
        });
        let fields: serde_json::Map<String, Value> = names
            .iter()
            .map(|n| (n.to_string(), json!({ "type": "array", "items": fragment })))
            .collect();
        json!({ "allOf": [row, {
            "type": "object",
            "properties": { crate::search::HIGHLIGHT_KEY: { "type": "object", "properties": fields, "additionalProperties": false } },
            "required": [crate::search::HIGHLIGHT_KEY],
        }] })
    };
    let pagination = components.add("Pagination", schema::pagination(true));
    let page = json!({
        "type": "object",
        "properties": { "data": { "type": "array", "items": row }, "pagination": pagination },
        "required": ["data", "pagination"],
    });
    op.respond("200", json_body("A page of matching rows.", page));
    op.respond("400", errors.error("`text` is missing or too long, or a parameter is not valid."));
    op.respond("503", errors.error("The search engine is not available right now."));
}

pub(crate) fn list_all<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &ListAll<S>, row: Value) {
    common(op, components, errors, &e.query, Pages::None, true);
    op.line("Every row: no page and no row limit.");
    op.respond("200", json_body("Every row.", json!({ "type": "array", "items": row })));
}

pub(crate) fn show<S>(op: &mut Op<'_>, components: &mut Components, errors: &Errors, e: &Show<S>, row: Value) {
    common(op, components, errors, &e.query, Pages::None, false);
    op.respond("200", json_body("The item.", row));
    op.not_found(errors);
}

/// `lists`: the endpoint returns many rows, in an order.
fn common(
    op: &mut Op<'_>,
    components: &mut Components,
    errors: &Errors,
    rules: &QueryRules,
    pages: Pages,
    lists: bool,
) {
    let params = params::query(components, &op.name, op.info.table, rules, pages);
    op.params(params);
    if lists {
        op.line(order_line(rules, op.info.table.primary_key.name));
    }
    if op.info.soft_delete.is_some() {
        let unless = if rules.with_trashed { " unless `trashed` is true" } else { "" };
        op.line(format!("Soft-deleted items are left out{unless}."));
    }
    op.respond("400", errors.error("A query or path parameter is not accepted (the message says which)."));
}

/// `Rows are ordered by -created_at, then id.`
fn order_line(rules: &QueryRules, pk: &str) -> String {
    let order: Vec<String> = rules
        .default_sort
        .iter()
        .map(|(c, o)| match o {
            Order::Asc => c.name.to_string(),
            Order::Desc => format!("-{}", c.name),
        })
        .collect();
    if order.is_empty() {
        format!("Rows are ordered by {pk} unless `sort` says otherwise.")
    } else {
        format!("Rows are ordered by {}, then {pk}, unless `sort` says otherwise.", order.join(", "))
    }
}
