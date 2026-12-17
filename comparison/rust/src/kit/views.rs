//! Views reshape rows on the response (hidden columns, added values). Includes bring related
//! rows when the client asks with `?with=`.

use sea_query::{Alias, Expr, Order, SelectStatement};
use serde_json::Value;

use super::db::{Conn, col, select_all};
use super::error::{ApiError, ApiResult};
use super::query::{Relation, Sort};
use super::request::Req;
use super::validation::Form;

#[derive(Clone, Copy, Default)]
pub struct View {
    pub hide: &'static [&'static str],
    pub map: Option<fn(Form) -> Form>,
}

/// The row as a client sees it: `fields` picks columns, the view hides and maps.
pub fn present(row: &Form, view: &View, fields: Option<&[String]>) -> Form {
    let mut out = row.clone();
    if let Some(map) = view.map {
        out = map(out);
    }
    out.retain(|key, _| {
        !view.hide.contains(&key.as_str()) && (!row.contains_key(key) || fields.is_none_or(|f| f.contains(key)))
    });
    out
}

pub struct Include {
    pub relation: &'static Relation,
    pub view: View,
    /// Columns a client may pick with `?with=name{a,b}`; none by default.
    pub fields: &'static [&'static str],
    /// has_many only: the order and the most rows per parent.
    pub order_by: Vec<Sort>,
    pub limit: Option<usize>,
    pub soft_delete: Option<&'static str>,
    /// Changes the query before it runs (after the link, before the soft delete and the limit).
    pub before_query: Option<fn(&mut SelectStatement, &Req)>,
}

impl Include {
    pub fn has_one(relation: &'static Relation, view: View) -> Self {
        Include {
            relation,
            view,
            fields: &[],
            order_by: Vec::new(),
            limit: None,
            soft_delete: None,
            before_query: None,
        }
    }
}

pub struct WithRequest<'r> {
    pub include: &'r Include,
    pub fields: Option<Vec<String>>,
}

/// `?with=author,posts{title}`.
pub fn parse_with<'r>(raw: &str, includes: &'r [Include]) -> ApiResult<Vec<WithRequest<'r>>> {
    let unacceptable = || ApiError::bad_request(format!("Unacceptable with: {raw}"));
    let mut tokens: Vec<String> = Vec::new();
    for c in raw.chars() {
        let word = c.is_ascii_alphanumeric() || c == '_';
        match tokens.last_mut() {
            Some(last) if word && last.chars().all(|l| l.is_ascii_alphanumeric() || l == '_') => last.push(c),
            _ if word || matches!(c, ',' | '|' | '{' | '}') => tokens.push(c.to_string()),
            _ if c == ' ' => tokens.push(",".into()),
            _ => return Err(unacceptable()),
        }
    }
    let is_name = |t: &str| t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let mut out: Vec<WithRequest<'r>> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if matches!(tokens[i].as_str(), "," | "|") {
            i += 1;
            continue;
        }
        if !is_name(&tokens[i]) {
            return Err(unacceptable());
        }
        let name = tokens[i].clone();
        let mut inner: Vec<String> = Vec::new();
        i += 1;
        if tokens.get(i).map(String::as_str) == Some("{") {
            i += 1;
            while i < tokens.len() && tokens[i] != "}" {
                match tokens[i].as_str() {
                    "," | "|" => {}
                    t if is_name(t) => inner.push(t.to_string()),
                    _ => return Err(unacceptable()),
                }
                i += 1;
            }
            if tokens.get(i).map(String::as_str) != Some("}") {
                return Err(unacceptable());
            }
            i += 1;
        }
        let include = includes
            .iter()
            .find(|inc| inc.relation.name == name)
            .ok_or_else(|| ApiError::bad_request(format!("Undefined relation: {name}")))?;
        let mut fields: Vec<String> = Vec::new();
        for field in inner {
            if include.relation.table.column(&field).is_none() {
                return Err(ApiError::bad_request(format!("It is not a field or a relation: {name}.{field}")));
            }
            if !include.fields.contains(&field.as_str()) {
                return Err(ApiError::bad_request(format!("The field `{field}` cannot be selected in `{name}`.")));
            }
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
        if out.iter().any(|w| w.include.relation.name == name) {
            return Err(ApiError::bad_request(format!("`{name}` is requested twice in with: {raw}")));
        }
        out.push(WithRequest { include, fields: (!fields.is_empty()).then_some(fields) });
    }
    Ok(out)
}

/// One `IN (..)` query per requested relation; the related rows are set on each row by name.
pub async fn load_includes(
    conn: &mut Conn<'_>,
    req: &Req,
    with: &[WithRequest<'_>],
    rows: &[Form],
    out: &mut [Form],
) -> ApiResult<()> {
    for WithRequest { include, fields } in with {
        let r = include.relation;
        let mut keys: Vec<i64> = rows
            .iter()
            .filter_map(|row| row.get(r.local).and_then(Value::as_i64))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        let mut related = Vec::new();
        if !keys.is_empty() {
            let mut stmt = select_all(r.table);
            stmt.and_where(Expr::col(Alias::new(r.remote)).is_in(keys));
            if let Some(hook) = include.before_query {
                hook(&mut stmt, req);
            }
            if let Some(column) = include.soft_delete {
                stmt.and_where(col(r.table.name, column).is_null());
            }
            for (column, order) in &include.order_by {
                stmt.order_by(Alias::new(*column), order.clone());
            }
            stmt.order_by(Alias::new("id"), Order::Asc);
            related = conn.select(r.table, &stmt).await?;
        }
        for (row, shown) in rows.iter().zip(out.iter_mut()) {
            let mut matching = related
                .iter()
                .filter(|rel| rel.get(r.remote) == row.get(r.local));
            let show = |rel: &Form| Value::Object(present(rel, &include.view, fields.as_deref()));
            let value = if r.many {
                Value::Array(
                    matching
                        .take(include.limit.unwrap_or(usize::MAX))
                        .map(show)
                        .collect(),
                )
            } else {
                matching.next().map_or(Value::Null, show)
            };
            shown.insert(r.name.to_string(), value);
        }
    }
    Ok(())
}
