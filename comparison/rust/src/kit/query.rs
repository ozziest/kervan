//! What a list request may ask in its query string: page, fields, sort, q (filter), with, and
//! how it becomes SQL. Every parameter is closed until the endpoint opens it.

use sea_query::{Alias, Cond, Condition, JoinType, LikeExpr, Order, SelectStatement, SimpleExpr};
use serde_json::{Value, json};

use super::db::{Conn, col};
use super::error::{ApiError, ApiResult};
use super::i18n::Lang;
use super::validation::type_error;
use super::views::{Include, WithRequest, parse_with};
use crate::schema::Table;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    NotEq,
    Gt,
    Gte,
    Lt,
    Lte,
    Like,
    NotLike,
    In,
    NotIn,
    Between,
    NotBetween,
    Null,
    NotNull,
}

impl Op {
    pub const EQUALITY: &[Op] = &[Op::Eq, Op::NotEq];
    pub const TEXT: &[Op] = &[Op::Eq, Op::NotEq, Op::Like, Op::NotLike];

    fn from_suffix(suffix: &str) -> Option<Op> {
        Some(match suffix {
            "$not" => Op::NotEq,
            "$gt" => Op::Gt,
            "$gte" => Op::Gte,
            "$lt" => Op::Lt,
            "$lte" => Op::Lte,
            "$like" => Op::Like,
            "$notLike" => Op::NotLike,
            "$in" => Op::In,
            "$notIn" => Op::NotIn,
            "$between" => Op::Between,
            "$notBetween" => Op::NotBetween,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::NotEq => "<>",
            Op::Gt => ">",
            Op::Gte => ">=",
            Op::Lt => "<",
            Op::Lte => "<=",
            Op::Like => "like",
            Op::NotLike => "not like",
            Op::In => "in",
            Op::NotIn => "not in",
            Op::Between => "between",
            Op::NotBetween => "not between",
            Op::Null => "is null",
            Op::NotNull => "is not null",
        }
    }
}

/// `posts.user_id → users.id` (has one) or `users.id ← posts.user_id` (has many).
#[derive(Debug)]
pub struct Relation {
    pub name: &'static str,
    pub local: &'static str,
    pub table: &'static Table,
    pub remote: &'static str,
    pub many: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PerPage {
    pub default: u64,
    pub min: u64,
    pub max: u64,
}

pub type Sort = (&'static str, Order);

/// What a list endpoint opens. Anything left empty is closed.
#[derive(Default)]
pub struct ListRules {
    pub per_page: Option<PerPage>,
    pub fields: Option<&'static [&'static str]>,
    pub sortable: Option<&'static [&'static str]>,
    pub default_sort: Vec<Sort>,
    pub filters: Vec<(&'static str, &'static [Op])>,
    pub related: Vec<(&'static Relation, &'static str, &'static [Op])>,
    pub includes: Vec<Include>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub relation: Option<&'static Relation>,
    pub table: &'static Table,
    pub column: &'static str,
}

#[derive(Debug, Clone)]
pub enum Filter {
    Cond { field: Field, op: Op, values: Vec<Value> },
    Group { or: bool, items: Vec<Filter> },
}

pub struct Conditions<'r> {
    pub page: u64,
    pub per_page: u64,
    pub fields: Option<Vec<String>>,
    pub sort: Vec<Sort>,
    pub filter: Option<Filter>,
    pub with: Vec<WithRequest<'r>>,
}

const MAX_DEPTH: usize = 6;
const MAX_CONDITIONS: usize = 40;
const MAX_IN: usize = 100;

fn bad(message: impl Into<String>) -> ApiError {
    ApiError::bad_request(message)
}

pub fn parse<'r>(query: &[(String, String)], rules: &'r ListRules, table: &'static Table) -> ApiResult<Conditions<'r>> {
    for (name, _) in query {
        let open = match name.as_str() {
            "fields" => rules.fields.is_some(),
            "sort" => rules.sortable.is_some(),
            "q" => !rules.filters.is_empty() || !rules.related.is_empty(),
            "with" => !rules.includes.is_empty(),
            "trashed" => false,
            "page" | "per_page" => rules.per_page.is_some(),
            _ => true,
        };
        if !open {
            return Err(bad(format!("The `{name}` parameter is not enabled on this endpoint.")));
        }
    }
    let get = |name: &str| {
        query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    let mut c = Conditions {
        page: 1,
        per_page: 0,
        fields: None,
        sort: rules.default_sort.clone(),
        filter: None,
        with: Vec::new(),
    };
    if let Some(rules) = rules.per_page {
        c.page = get("page")
            .and_then(|p| p.parse::<u64>().ok())
            .filter(|p| *p >= 1)
            .unwrap_or(1);
        c.per_page = match get("per_page") {
            None => rules.default,
            Some(raw) => raw
                .parse::<u64>()
                .ok()
                .filter(|n| (rules.min..=rules.max).contains(n))
                .ok_or_else(|| {
                    bad(format!(
                        "Unacceptable 'per_page' value! Current value is '{raw}'. It should be between {}-{}",
                        rules.min, rules.max
                    ))
                })?,
        };
    }
    if let (Some(raw), Some(allowed)) = (get("fields"), rules.fields) {
        c.fields = parse_fields(raw, allowed, table)?;
    }
    if let (Some(raw), Some(allowed)) = (get("sort").filter(|s| !s.trim().is_empty()), rules.sortable) {
        c.sort = parse_sort(raw, allowed, table)?;
    }
    if let Some(raw) = get("q") {
        c.filter = Some(parse_filter(raw, rules, table)?);
    }
    if let Some(raw) = get("with").filter(|w| !w.trim().is_empty()) {
        c.with = parse_with(raw, &rules.includes)?;
    }
    Ok(c)
}

fn parse_fields(raw: &str, allowed: &[&str], table: &Table) -> ApiResult<Option<Vec<String>>> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "*" {
        return Ok(None);
    }
    let mut picked: Vec<String> = Vec::new();
    for name in raw.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        if table.column(name).is_none() {
            return Err(bad(format!("Undefined column names: {name}")));
        }
        if !allowed.contains(&name) {
            return Err(bad(format!("The field `{name}` cannot be selected on this endpoint.")));
        }
        if !picked.iter().any(|p| p == name) {
            picked.push(name.to_string());
        }
    }
    Ok(Some(picked))
}

fn parse_sort(raw: &str, allowed: &[&'static str], table: &Table) -> ApiResult<Vec<Sort>> {
    let mut out: Vec<Sort> = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|i| !i.is_empty()) {
        let (name, order) = match item.strip_prefix('-') {
            Some(name) => (name, Order::Desc),
            None => (item.strip_prefix('+').unwrap_or(item), Order::Asc),
        };
        if table.column(name).is_none() {
            return Err(bad(format!("Undefined column names: {name}")));
        }
        let Some(column) = allowed.iter().find(|c| **c == name) else {
            return Err(bad(format!("Sorting by `{name}` is not allowed. Allowed: {}", allowed.join(", "))));
        };
        if out.iter().any(|(c, _)| c == column) {
            return Err(bad(format!("`{name}` is sorted twice.")));
        }
        out.push((column, order));
    }
    Ok(out)
}

// ---- q: the JSON filter ----------------------------------------------------------------------

struct Parser<'a> {
    rules: &'a ListRules,
    table: &'static Table,
    count: usize,
}

pub fn parse_filter(raw: &str, rules: &ListRules, table: &'static Table) -> ApiResult<Filter> {
    let json: Value = serde_json::from_str(raw).map_err(|_| bad(format!("Unacceptable query string: {raw}")))?;
    Ok(Parser { rules, table, count: 0 }.node(&json, 1)?.1)
}

impl Parser<'_> {
    /// A node, and the prefix of its first key (which joins it to the node before it).
    fn node(&mut self, json: &Value, depth: usize) -> ApiResult<(Option<bool>, Filter)> {
        if depth > MAX_DEPTH {
            return Err(bad(format!("The filter is nested too deeply (more than {MAX_DEPTH} levels).")));
        }
        let mut items: Vec<(Option<bool>, Filter)> = Vec::new();
        match json {
            Value::Object(map) => {
                for (key, value) in map {
                    let (or, rest) = match (key.strip_prefix("$or."), key.strip_prefix("$and.")) {
                        (Some(rest), _) => (Some(true), rest),
                        (_, Some(rest)) => (Some(false), rest),
                        _ => (None, key.as_str()),
                    };
                    items.push((or, self.cond(rest, value)?));
                }
            }
            Value::Array(list) => {
                for element in list {
                    items.push(self.node(element, depth + 1)?);
                }
            }
            _ => return Err(bad("The filter must be a JSON object or array.")),
        }
        let Some(first) = items.first().map(|(prefix, _)| *prefix) else {
            return Err(bad("A filter group is empty."));
        };
        let joins: Vec<bool> = items
            .iter()
            .skip(1)
            .map(|(prefix, _)| prefix.unwrap_or(false))
            .collect();
        if joins.iter().any(|j| *j != joins[0]) {
            return Err(bad(
                "Ambiguous filter: AND and OR are mixed at the same level. Group conditions with arrays, e.g. [{\"a\":1},[{\"$or.b\":2},{\"c\":3}]]",
            ));
        }
        let mut filters: Vec<Filter> = items.into_iter().map(|(_, f)| f).collect();
        let filter = if filters.len() == 1 && json.is_object() {
            filters.remove(0)
        } else {
            Filter::Group { or: joins.first().copied().unwrap_or(false), items: filters }
        };
        Ok((first, filter))
    }

    fn cond(&mut self, key: &str, value: &Value) -> ApiResult<Filter> {
        self.count += 1;
        if self.count > MAX_CONDITIONS {
            return Err(bad(format!("The filter has too many conditions (more than {MAX_CONDITIONS}).")));
        }
        let (name, suffix) = match key.rsplit_once(".$") {
            Some((name, op)) => (name, Some(op)),
            None => (key, None),
        };
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            return Err(bad(format!("Unacceptable field name: {key}")));
        }
        if name.starts_with('.') || name.ends_with('.') || name.matches('.').count() > 1 {
            return Err(bad(format!("You have to define the column specifically: {key}")));
        }
        let mut op = match suffix {
            None => Op::Eq,
            Some(s) => {
                Op::from_suffix(&format!("${s}")).ok_or_else(|| bad(format!("Unknown filter operator: ${s}")))?
            }
        };
        if value.is_null() {
            op = match op {
                Op::Eq => Op::Null,
                Op::NotEq => Op::NotNull,
                _ => return Err(bad(format!("null is only allowed with = and $not: {key}"))),
            };
        }
        let (field, allowed) = self.field(name)?;
        if !allowed.contains(&op) {
            let list = allowed
                .iter()
                .map(|o| o.label())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(bad(format!("The filter `{name} {}` is not allowed. Allowed on {name}: {list}", op.label())));
        }
        let column = field
            .table
            .column(field.column)
            .expect("allowed filters name real columns");
        let typed = |v: &Value| match type_error(column, v) {
            Some(message) => Err(bad(format!("Invalid filter value for {name}: {}", message.render(Lang::En)))),
            None => Ok(v.clone()),
        };
        let values = match op {
            Op::Null | Op::NotNull => Vec::new(),
            Op::In | Op::NotIn => {
                let list = value
                    .as_array()
                    .ok_or_else(|| bad(format!("{key} needs an array of values.")))?;
                if list.is_empty() || list.len() > MAX_IN {
                    return Err(bad(format!("{key} needs 1 to {MAX_IN} values.")));
                }
                list.iter().map(typed).collect::<ApiResult<_>>()?
            }
            Op::Between | Op::NotBetween => match value.as_array().map(Vec::as_slice) {
                Some([a, b]) => vec![typed(a)?, typed(b)?],
                _ => return Err(bad(format!("{key} needs exactly two values: [from, to]."))),
            },
            Op::Like | Op::NotLike => {
                let text = value
                    .as_str()
                    .ok_or_else(|| bad(format!("{key} needs a text value.")))?;
                vec![json!(like_pattern(text))]
            }
            _ => vec![typed(value)?],
        };
        Ok(Filter::Cond { field, op, values })
    }

    fn field(&self, name: &str) -> ApiResult<(Field, &'static [Op])> {
        let not_allowed = || bad(format!("Filtering on `{name}` is not allowed on this endpoint."));
        match name.split_once('.') {
            None => {
                let Some(column) = self.table.column(name) else {
                    return Err(bad(format!("Undefined column names: {name}")));
                };
                let (_, ops) = self
                    .rules
                    .filters
                    .iter()
                    .find(|(c, _)| *c == name)
                    .ok_or_else(not_allowed)?;
                Ok((Field { relation: None, table: self.table, column: column.name }, ops))
            }
            Some((relation, column)) => {
                let (r, c, ops) = self
                    .rules
                    .related
                    .iter()
                    .find(|(r, c, _)| r.name == relation && *c == column)
                    .ok_or_else(not_allowed)?;
                Ok((Field { relation: Some(*r), table: r.table, column: c }, ops))
            }
        }
    }
}

/// Only `*` is a wildcard: `\`, `%` and `_` match themselves.
fn like_pattern(text: &str) -> String {
    let mut pattern = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '%' | '_' => {
                pattern.push('\\');
                pattern.push(c);
            }
            '*' => pattern.push('%'),
            _ => pattern.push(c),
        }
    }
    pattern
}

impl Filter {
    fn relations(&self, out: &mut Vec<&'static Relation>) {
        match self {
            Filter::Cond { field, .. } => {
                if let Some(r) = field
                    .relation
                    .filter(|r| !out.iter().any(|o| o.name == r.name))
                {
                    out.push(r);
                }
            }
            Filter::Group { items, .. } => items.iter().for_each(|f| f.relations(out)),
        }
    }

    fn condition(&self, conn: &Conn<'_>, table: &Table) -> ApiResult<Condition> {
        match self {
            Filter::Group { or, items } => {
                let mut cond = if *or { Cond::any() } else { Cond::all() };
                for item in items {
                    cond = cond.add(item.condition(conn, table)?);
                }
                Ok(cond)
            }
            Filter::Cond { field, op, values } => {
                let owner = field.relation.map_or(table.name, |r| r.name);
                let c = col(owner, field.column);
                let v = |i: usize| conn.value(field.table, field.column, &values[i]);
                let all = || {
                    values
                        .iter()
                        .map(|x| conn.value(field.table, field.column, x))
                        .collect::<ApiResult<Vec<_>>>()
                };
                let like = |i: usize| LikeExpr::new(values[i].as_str().unwrap_or_default()).escape('\\');
                let expr: SimpleExpr = match op {
                    Op::Eq => c.eq(v(0)?),
                    Op::NotEq => c.ne(v(0)?),
                    Op::Gt => c.gt(v(0)?),
                    Op::Gte => c.gte(v(0)?),
                    Op::Lt => c.lt(v(0)?),
                    Op::Lte => c.lte(v(0)?),
                    Op::Like => c.like(like(0)),
                    Op::NotLike => c.not_like(like(0)),
                    Op::In => c.is_in(all()?),
                    Op::NotIn => c.is_not_in(all()?),
                    Op::Between => c.between(v(0)?, v(1)?),
                    Op::NotBetween => c.not_between(v(0)?, v(1)?),
                    Op::Null => c.is_null(),
                    Op::NotNull => c.is_not_null(),
                };
                Ok(Cond::all().add(expr))
            }
        }
    }

    /// The client's filter, as one parenthesized group ANDed with the endpoint's own conditions.
    pub fn apply(&self, stmt: &mut SelectStatement, conn: &Conn<'_>, table: &Table) -> ApiResult<()> {
        let mut relations = Vec::new();
        self.relations(&mut relations);
        for r in relations {
            stmt.join_as(
                JoinType::LeftJoin,
                Alias::new(r.table.name),
                Alias::new(r.name),
                col(r.name, r.remote).equals((Alias::new(table.name), Alias::new(r.local))),
            );
        }
        stmt.cond_where(self.condition(conn, table)?);
        Ok(())
    }
}

/// ORDER BY the sort, then the primary key (so pages never overlap).
pub fn apply_sort(stmt: &mut SelectStatement, sort: &[Sort], table: &Table) {
    for (column, order) in sort {
        stmt.order_by((Alias::new(table.name), Alias::new(*column)), order.clone());
    }
    if !sort.iter().any(|(c, _)| *c == "id") {
        stmt.order_by((Alias::new(table.name), Alias::new("id")), Order::Asc);
    }
}

pub fn pagination(total: u64, c: &Conditions<'_>, count: usize) -> Value {
    let from = (c.page - 1) * c.per_page;
    json!({
        "total": total,
        "lastPage": total.div_ceil(c.per_page),
        "perPage": c.per_page,
        "currentPage": c.page,
        "from": from,
        "to": from + count as u64,
    })
}
