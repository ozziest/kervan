//! The parsed `q` filter. Built only by `parse_filter` (from the client's JSON, checked against
//! the endpoint's `Filters`), so every column in it is an allowed schema const and every value
//! has been converted to its column type.

#[cfg(feature = "mysql")]
use sea_query::{BinOper, Func};
use sea_query::{Cond, Condition, Expr, ExprTrait, LikeExpr, Query};

use super::Op;
use crate::db::Backend;
use crate::schema::{Column, Relation};
use crate::value::SqlValue;

/// How the items of a group are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connector {
    And,
    Or,
}

/// A column of the resource table, or of a related table: a `has_one` table is joined as the
/// relation's name; a `has_many` or `through` table is read in an `EXISTS (..)` subquery.
// A `Relation` is a few columns; filters are small and short-lived, so no box.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilterField {
    Column(Column),
    Related(Relation, Column),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FilterValue {
    None,
    One(SqlValue),
    Many(Vec<SqlValue>),
    Two(SqlValue, SqlValue),
}

/// One condition: `age > 18`.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterCond {
    pub field: FilterField,
    pub op: Op,
    pub(crate) value: FilterValue,
    /// The client's value as JSON, for `describe`.
    pub(crate) shown: String,
}

/// A `q` filter: a condition, or a group of filters joined by one connector.
#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    Cond(Box<FilterCond>),
    Group(Connector, Vec<Filter>),
}

impl FilterField {
    /// `age` or `role.title`.
    pub fn name(&self) -> String {
        match self {
            FilterField::Column(c) => c.name.to_string(),
            FilterField::Related(r, c) => format!("{}.{}", r.name, c.name),
        }
    }

    pub fn column(&self) -> Column {
        match self {
            FilterField::Column(c) | FilterField::Related(_, c) => *c,
        }
    }

    fn expr(&self) -> Expr {
        match self {
            FilterField::Column(c) => Expr::col((c.table, c.name)),
            // In its EXISTS subquery the related table keeps its own name.
            FilterField::Related(r, c) if r.kind.is_many() => Expr::col((c.table, c.name)),
            // The related table is joined under the relation's name (see `SelectQuery::join`).
            FilterField::Related(r, c) => Expr::col((r.name, c.name)),
        }
    }

    /// The has_many / through relation whose rows this field is on.
    fn many(&self) -> Option<Relation> {
        match self {
            FilterField::Related(r, _) if r.kind.is_many() => Some(*r),
            _ => None,
        }
    }
}

/// What the `EXISTS (..)` of a has_many / through filter also requires of the related rows, per
/// relation name: not soft-deleted, and inside the related table's row scope. Made per request.
#[derive(Debug, Clone, Default)]
pub(crate) struct RelatedRows(pub(crate) Vec<(&'static str, Condition)>);

impl RelatedRows {
    fn get(&self, relation: &str) -> Option<&Condition> {
        self.0
            .iter()
            .find(|(name, _)| *name == relation)
            .map(|(_, c)| c)
    }
}

impl Filter {
    /// The relations this filter uses: has_one ones are joined, the others read in `EXISTS (..)`.
    pub fn relations(&self) -> Vec<Relation> {
        let mut out = Vec::new();
        self.collect_relations(&mut out);
        out
    }

    fn collect_relations(&self, out: &mut Vec<Relation>) {
        match self {
            Filter::Cond(c) => {
                if let FilterField::Related(r, _) = c.field
                    && !out.contains(&r)
                {
                    out.push(r);
                }
            }
            Filter::Group(_, items) => items.iter().for_each(|f| f.collect_relations(out)),
        }
    }

    /// `(age > 18 OR name like "%Ada%")`, for logs and tests.
    pub fn describe(&self) -> String {
        match self {
            Filter::Cond(c) => match c.value {
                FilterValue::None => format!("{} {}", c.field.name(), c.op.label()),
                _ => format!("{} {} {}", c.field.name(), c.op.label(), c.shown),
            },
            Filter::Group(_, items) if items.len() == 1 => items[0].describe(),
            Filter::Group(connector, items) => {
                let joiner = if *connector == Connector::And { " AND " } else { " OR " };
                format!(
                    "({})",
                    items
                        .iter()
                        .map(Filter::describe)
                        .collect::<Vec<_>>()
                        .join(joiner)
                )
            }
        }
    }

    /// The SQL condition. `backend` decides only how `$iLike` is written.
    ///
    /// Conditions on a has_many / through relation become `EXISTS (..)`: the conditions of one
    /// group on the same relation share one `EXISTS`, so they describe the same related row
    /// (`{"courses.title":"Math","courses.credits":{"$gt":3}}`: one course that is both). With
    /// `$or.` that is the same as one `EXISTS` each; separate groups (an array) are separate rows.
    pub(crate) fn condition(&self, backend: Backend, related: &RelatedRows) -> Condition {
        match self {
            Filter::Cond(c) => match c.field.many() {
                Some(relation) => Cond::all().add(exists(relation, Cond::all().add(c.expr(backend)), related)),
                None => Cond::all().add(c.expr(backend)),
            },
            Filter::Group(connector, items) => {
                let empty = || if *connector == Connector::And { Cond::all() } else { Cond::any() };
                let mut group = empty();
                let mut many: Vec<(Relation, Condition)> = Vec::new();
                for item in items {
                    let on_many = match item {
                        Filter::Cond(c) => c.field.many().map(|r| (r, c)),
                        Filter::Group(..) => None,
                    };
                    let Some((relation, c)) = on_many else {
                        group = group.add(item.condition(backend, related));
                        continue;
                    };
                    match many.iter_mut().find(|(r, _)| *r == relation) {
                        Some((_, inner)) => *inner = std::mem::replace(inner, Cond::all()).add(c.expr(backend)),
                        None => many.push((relation, empty().add(c.expr(backend)))),
                    }
                }
                for (relation, inner) in many {
                    group = group.add(exists(relation, inner, related));
                }
                group
            }
        }
    }
}

/// `EXISTS (SELECT 1 FROM comments WHERE comments.post_id = posts.id AND (<inner>) ..)`, or over
/// the pivot: `EXISTS (SELECT 1 FROM enrollments JOIN courses ON courses.id =
/// enrollments.course_id WHERE enrollments.student_id = students.id AND (<inner>) ..)`.
/// Each row of the outer table comes once, however many related rows match.
fn exists(relation: Relation, inner: Condition, related: &RelatedRows) -> Expr {
    let (local, remote) = (relation.local, relation.remote);
    let mut sub = Query::select();
    sub.expr(Expr::val(1));
    let link = match relation.pivot {
        None => {
            sub.from(remote.table);
            Expr::col((remote.table, remote.name)).equals((local.table, local.name))
        }
        Some(pivot) => {
            sub.from(pivot.table()).inner_join(
                remote.table,
                Expr::col((remote.table, remote.name)).equals((pivot.table(), pivot.remote.name)),
            );
            Expr::col((pivot.table(), pivot.local.name)).equals((local.table, local.name))
        }
    };
    let mut cond = Cond::all().add(link);
    // `AND audiences.target_type = 'activities'`: the relation's fixed conditions (both tables).
    for eq in relation.fixed.iter() {
        cond = cond.add(Expr::col((eq.column.table, eq.column.name)).eq(eq.sql()));
    }
    cond = cond.add(inner);
    if let Some(extra) = related.get(relation.name) {
        cond = cond.add(extra.clone());
    }
    sub.cond_where(cond);
    Expr::exists(sub)
}

impl FilterCond {
    pub(crate) fn expr(&self, backend: Backend) -> Expr {
        #[cfg(not(feature = "mysql"))]
        let _ = backend;
        let col = self.field.expr();
        match (&self.op, &self.value) {
            (Op::Null, _) => col.is_null(),
            (Op::NotNull, _) => col.is_not_null(),
            (Op::Eq, FilterValue::One(v)) => col.eq(v.clone()),
            (Op::NotEq, FilterValue::One(v)) => col.ne(v.clone()),
            (Op::Gt, FilterValue::One(v)) => col.gt(v.clone()),
            (Op::Gte, FilterValue::One(v)) => col.gte(v.clone()),
            (Op::Lt, FilterValue::One(v)) => col.lt(v.clone()),
            (Op::Lte, FilterValue::One(v)) => col.lte(v.clone()),
            (Op::Like, FilterValue::One(v)) => col.like(like_pattern(v)),
            (Op::NotLike, FilterValue::One(v)) => col.not_like(like_pattern(v)),
            #[cfg(feature = "mysql")]
            (Op::ILike | Op::NotILike, FilterValue::One(v)) if backend == Backend::MySql => {
                lower_like(col, v, self.op == Op::NotILike)
            }
            (Op::ILike, FilterValue::One(v)) => pg_ilike(col, v, false),
            (Op::NotILike, FilterValue::One(v)) => pg_ilike(col, v, true),
            (Op::In, FilterValue::Many(vs)) => col.is_in(vs.clone()),
            (Op::NotIn, FilterValue::Many(vs)) => col.is_not_in(vs.clone()),
            (Op::Between, FilterValue::Two(a, b)) => col.between(a.clone(), b.clone()),
            (Op::NotBetween, FilterValue::Two(a, b)) => col.not_between(a.clone(), b.clone()),
            // `parse_filter` pairs every operator with its value shape; anything else matches nothing.
            _ => Expr::val(false),
        }
    }
}

/// The pattern `parse_filter` made (`*` → `%`, the client's `%`, `_` and `\\` escaped), with
/// `ESCAPE '\\'` said out loud: the escape character is the same on every backend.
fn like_pattern(value: &SqlValue) -> LikeExpr {
    LikeExpr::new(pattern_text(value)).escape('\\')
}

fn pattern_text(value: &SqlValue) -> String {
    match value {
        SqlValue::String(Some(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// PostgreSQL `ILIKE`, from a fixed template: sea-query 1.0 writes `ILIKE ($1 ESCAPE ..)`,
/// which PostgreSQL refuses. The pattern and the escape character are bound values.
fn pg_ilike(col: Expr, value: &SqlValue, not: bool) -> Expr {
    let template = if not { "($1 NOT ILIKE $2 ESCAPE $3)" } else { "($1 ILIKE $2 ESCAPE $3)" };
    Expr::cust_with_exprs(template, [col, Expr::val(pattern_text(value)), Expr::val("\\")])
}

/// MySQL has no `ILIKE`: `LOWER(col) [NOT] LIKE LOWER(?) ESCAPE ?`. Both sides are lowered by the
/// database, with the column's collation, so the comparison does not depend on Rust's rules.
#[cfg(feature = "mysql")]
fn lower_like(col: Expr, value: &SqlValue, not: bool) -> Expr {
    let op = if not { BinOper::NotLike } else { BinOper::Like };
    let pattern = Expr::expr(Func::lower(Expr::val(pattern_text(value)))).binary(BinOper::Escape, Expr::val("\\"));
    Expr::expr(Func::lower(col)).binary(op, pattern)
}
