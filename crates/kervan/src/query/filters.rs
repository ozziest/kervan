use super::Op;
use crate::schema::{Column, Relation};

/// Which columns a client may filter on with `q`, and with which operators. Nothing is allowed
/// unless listed:
///
/// Built by the endpoint methods, one line per column:
///
/// ```ignore
/// users.paginate(PAGINATE_DEFAULTS)
///     .filter(AGE, Ops::COMPARE)                         // =, <>, >, >=, <, <=
///     .filter(NAME, [Op::Eq, Op::Like])
///     .filter_related(USER_ROLE, roles::TITLE, [Op::Eq])    // ?q={"role.title":"Admin"}
///     .filter_related(USER_POSTS, posts::TITLE, [Op::Like]); // users with at least one such post
/// ```
#[derive(Clone, Debug, Default)]
pub struct Filters {
    pub(crate) columns: Vec<(Column, Vec<Op>)>,
    pub(crate) related: Vec<(Relation, Column, Vec<Op>)>,
    /// `(table, column)` of every resource with `.soft_delete(..)`, set by `Api::build()`: a
    /// deleted row of a has_many / through table never matches.
    pub(crate) soft_deletes: Vec<(&'static str, Column)>,
}

impl Filters {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Allows `ops` on a column of the resource table. Calling it again for the same column adds
    /// operators.
    pub(crate) fn column(&mut self, column: Column, ops: impl AsRef<[Op]>) {
        let ops = ops.as_ref();
        match self.columns.iter_mut().find(|(c, _)| *c == column) {
            Some((_, existing)) => extend_unique(existing, ops),
            None => self.columns.push((column, dedup(ops))),
        }
    }

    /// Allows `ops` on a column of a related table: `?q={"<relation name>.<column>": ..}`.
    /// has_one: one `LEFT JOIN` per relation used. has_many / through: `EXISTS (..)`, a row
    /// matches when at least one of its related rows does.
    pub(crate) fn related(&mut self, relation: Relation, column: Column, ops: impl AsRef<[Op]>) {
        let ops = ops.as_ref();
        match self
            .related
            .iter_mut()
            .find(|(r, c, _)| *r == relation && *c == column)
        {
            Some((_, _, existing)) => extend_unique(existing, ops),
            None => self.related.push((relation, column, dedup(ops))),
        }
    }

    /// `age: =, >, < · role.title: =`, for `--explain`.
    pub fn describe(&self) -> String {
        let ops = |ops: &[Op]| ops.iter().map(Op::label).collect::<Vec<_>>().join(", ");
        let mut parts: Vec<String> = self
            .columns
            .iter()
            .map(|(c, o)| format!("{}: {}", c.name, ops(o)))
            .collect();
        parts.extend(
            self.related
                .iter()
                .map(|(r, c, o)| format!("{}.{}: {}", r.name, c.name, ops(o))),
        );
        parts.join(" · ")
    }
}

fn dedup(ops: &[Op]) -> Vec<Op> {
    let mut out = Vec::new();
    extend_unique(&mut out, ops);
    out
}

fn extend_unique(into: &mut Vec<Op>, ops: &[Op]) {
    for op in ops {
        if !into.contains(op) {
            into.push(*op);
        }
    }
}
