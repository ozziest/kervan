use sea_query::{
    Cond, Condition, Expr, ExprTrait, Func, JoinType, NullOrdering, Query, SelectStatement, WindowStatement,
};
use serde_json::Value;

use super::typed::code_value;
use crate::error::Halt;
use crate::schema::{Column, Relation, Table};

/// The row number column of a `limit_per` query; never selected by the outer query.
const ROW_NUMBER: &str = "kervan_row_number";

fn sql_order(order: Order) -> sea_query::Order {
    match order {
        Order::Asc => sea_query::Order::Asc,
        Order::Desc => sea_query::Order::Desc,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
}

/// A `SELECT` on one table. Handlers build it; `before_query` hooks can narrow it:
///
/// ```ignore
/// ctx.query.where_eq(posts::USER_ID, user_id)?;
/// ```
///
/// It always selects the table's generated columns explicitly (never `*`), so every row can be
/// decoded with the schema types.
#[derive(Debug, Clone)]
pub struct SelectQuery {
    table: &'static Table,
    cond: Condition,
    conditions: Vec<String>,
    order: Vec<(Column, Order)>,
    /// `LEFT JOIN remote AS <relation name>` for related filters (has_one only).
    joins: Vec<Relation>,
    limit: Option<u64>,
    offset: Option<u64>,
    /// At most n rows per value of the column (has_many includes): `ROW_NUMBER() OVER
    /// (PARTITION BY column ORDER BY ..)` in a subquery, so all parents still take one query.
    per_group: Option<(Column, u64)>,
    /// Read the order backwards (cursor pages before a cursor): every direction flipped and
    /// NULLs first, so the rows come out exactly reversed.
    reversed: bool,
    /// A `through` relation's pivot table, joined: `JOIN enrollments ON enrollments.course_id =
    /// courses.id`. Its columns may be used in conditions; `pivot_columns` are also selected.
    pivot: Option<Relation>,
    /// Pivot columns selected under an alias (`kervan_pivot_enrolled_at`), read with their types.
    pivot_columns: Vec<(String, Column)>,
}

impl SelectQuery {
    pub fn new(table: &'static Table) -> Self {
        Self {
            table,
            cond: Cond::all(),
            conditions: Vec::new(),
            order: Vec::new(),
            joins: Vec::new(),
            limit: None,
            offset: None,
            per_group: None,
            reversed: false,
            pivot: None,
            pivot_columns: Vec::new(),
        }
    }

    pub fn table(&self) -> &'static Table {
        self.table
    }

    /// `AND column = value`. The value is converted to the column type; a mismatch (or a column
    /// of another table) is a programmer error and returns a 500 with an explanation.
    pub fn where_eq(&mut self, column: Column, value: impl Into<Value>) -> Result<&mut Self, Halt> {
        let value = value.into();
        if Value::is_null(&value) {
            return self.where_null(column);
        }
        let typed = self.typed("where_eq", column, &value)?;
        self.add(Expr::col((column.table, column.name)).eq(typed), format!("{} = {value}", column.qualified()));
        Ok(self)
    }

    /// `AND column IS NULL`.
    pub fn where_null(&mut self, column: Column) -> Result<&mut Self, Halt> {
        self.check(column, "where_null")?;
        self.add(Expr::col((column.table, column.name)).is_null(), format!("{} IS NULL", column.qualified()));
        Ok(self)
    }

    /// `AND column IS NOT NULL`.
    pub fn where_not_null(&mut self, column: Column) -> Result<&mut Self, Halt> {
        self.check(column, "where_not_null")?;
        self.add(Expr::col((column.table, column.name)).is_not_null(), format!("{} IS NOT NULL", column.qualified()));
        Ok(self)
    }

    /// Appends an `ORDER BY` column (of the query's own table).
    pub fn order_by(&mut self, column: Column, order: Order) -> Result<&mut Self, Halt> {
        self.check_own(column, "order_by")?;
        self.order.push((column, order));
        Ok(self)
    }

    pub fn limit(&mut self, limit: u64) -> &mut Self {
        self.limit = Some(limit);
        self
    }

    pub fn offset(&mut self, offset: u64) -> &mut Self {
        self.offset = Some(offset);
        self
    }

    /// `AND column > value` (reindex reads in primary key order, one chunk after another).
    pub(crate) fn where_greater(&mut self, column: Column, value: Value) -> Result<&mut Self, Halt> {
        let typed = self.typed("where_greater", column, &value)?;
        self.add(Expr::col((column.table, column.name)).gt(typed), format!("{} > {value}", column.qualified()));
        Ok(self)
    }

    /// `AND column IN (..)` with already typed values (include loading).
    pub(crate) fn where_in(&mut self, column: Column, values: Vec<crate::value::SqlValue>) -> Result<&mut Self, Halt> {
        self.check(column, "where_in")?;
        let text = format!("{} IN ({} values)", column.qualified(), values.len());
        self.add(Expr::col((column.table, column.name)).is_in(values), text);
        Ok(self)
    }

    /// Reads the order backwards (see `reversed`).
    pub(crate) fn reverse_order(&mut self) -> &mut Self {
        self.reversed = !self.reversed;
        self
    }

    /// The `ORDER BY` columns, in order.
    pub(crate) fn order(&self) -> &[(Column, Order)] {
        &self.order
    }

    /// True when the query already orders by `column`.
    /// At most `n` rows for each value of `column`, the first ones in this query's order.
    pub(crate) fn limit_per(&mut self, column: Column, n: u64) -> Result<&mut Self, Halt> {
        self.check(column, "limit_per")?;
        self.per_group = Some((column, n));
        Ok(self)
    }

    /// True when an order, limit or offset is set (an include hook may not set them).
    pub(crate) fn shapes_rows(&self) -> bool {
        !self.order.is_empty() || self.limit.is_some() || self.offset.is_some() || self.per_group.is_some()
    }

    pub fn is_ordered_by(&self, column: Column) -> bool {
        self.order.iter().any(|(c, _)| *c == column)
    }

    /// `AND (<group>)`: the client's `q` filter, as one parenthesized group.
    pub(crate) fn and_group(&mut self, group: Condition, text: String) {
        self.cond = std::mem::replace(&mut self.cond, Cond::all()).add(group);
        self.conditions.push(text);
    }

    /// `LEFT JOIN <remote table> AS <relation name> ON <name>.<key> = <table>.<fk>`, once per relation.
    pub(crate) fn join(&mut self, relation: Relation) {
        if !self.joins.contains(&relation) {
            self.joins.push(relation);
        }
    }

    /// Joins the pivot table of a `through` relation that ends at this table:
    /// `JOIN enrollments ON enrollments.course_id = courses.id`. A course linked twice comes twice.
    pub(crate) fn through(&mut self, relation: Relation) -> Result<&mut Self, Halt> {
        if relation.pivot.is_none() || relation.remote.table != self.table.name {
            return Err(Halt::internal(format!(
                "through: `{}` ({}) is not a through relation that ends at {}",
                relation.name,
                relation.describe(),
                self.table.name
            )));
        }
        self.pivot = Some(relation);
        // The relation's fixed conditions on the other table (this one); the pivot's are in the
        // JOIN (`add_joins`).
        for eq in relation.remote_fixed() {
            self.add(Expr::col((eq.column.table, eq.column.name)).eq(eq.sql()), eq.describe());
        }
        Ok(self)
    }

    /// Also selects a pivot column, under `alias` (needs `through`).
    pub(crate) fn select_pivot(&mut self, column: Column, alias: String) -> Result<&mut Self, Halt> {
        if self
            .pivot
            .and_then(|r| r.pivot)
            .is_none_or(|p| p.table() != column.table)
        {
            return Err(Halt::internal(format!(
                "select_pivot: {} is not a column of the joined pivot",
                column.qualified()
            )));
        }
        self.pivot_columns.push((alias, column));
        Ok(self)
    }

    /// The pivot columns selected with their aliases (for decoding).
    pub(crate) fn pivot_columns(&self) -> &[(String, Column)] {
        &self.pivot_columns
    }

    /// Human-readable conditions, for logs and tests: `["users.id = 7"]`.
    pub fn describe_conditions(&self) -> &[String] {
        &self.conditions
    }

    pub(crate) fn select_stmt(&self) -> SelectStatement {
        let mut stmt = Query::select();
        stmt.columns(self.table.columns.iter().map(|c| (c.table, c.name)))
            .from(self.table.name);
        for (alias, column) in &self.pivot_columns {
            stmt.expr_as(Expr::col((column.table, column.name)), sea_query::Alias::new(alias.as_str()));
        }
        self.add_joins(&mut stmt);
        stmt.cond_where(self.cond.clone());
        if let Some((column, n)) = self.per_group {
            // The inner query numbers each group's rows; the outer one (under the table's own
            // name, so the columns stay `table.column`) keeps the first n.
            let mut window = WindowStatement::partition_by((column.table, column.name));
            for (column, order) in &self.order {
                window.order_by_with_nulls((column.table, column.name), sql_order(*order), NullOrdering::Last);
            }
            stmt.expr_window_as(Expr::cust("ROW_NUMBER()"), window, ROW_NUMBER);
            let inner = stmt;
            stmt = Query::select();
            stmt.columns(self.table.columns.iter().map(|c| (c.table, c.name)))
                .from_subquery(inner, self.table.name)
                .and_where(Expr::col(ROW_NUMBER).lte(n));
            for (alias, _) in &self.pivot_columns {
                stmt.column((sea_query::Alias::new(self.table.name), sea_query::Alias::new(alias.as_str())));
            }
        }
        for (column, order) in &self.order {
            // NULLs last in both directions, on every backend (SQLite and PostgreSQL disagree
            // by default), so the same request gives the same order everywhere.
            if self.reversed {
                let flipped = if *order == Order::Asc { Order::Desc } else { Order::Asc };
                stmt.order_by_with_nulls((column.table, column.name), sql_order(flipped), NullOrdering::First);
            } else {
                stmt.order_by_with_nulls((column.table, column.name), sql_order(*order), NullOrdering::Last);
            }
        }
        if let Some(limit) = self.limit {
            stmt.limit(limit);
        }
        if let Some(offset) = self.offset {
            stmt.offset(offset);
        }
        stmt
    }

    pub(crate) fn count_stmt(&self) -> SelectStatement {
        let mut stmt = Query::select();
        stmt.expr(Func::count(Expr::col(sea_query::Asterisk)))
            .from(self.table.name);
        self.add_joins(&mut stmt);
        stmt.cond_where(self.cond.clone());
        stmt
    }

    /// Joined under the relation's name, so a self-relation (categories → categories) works and
    /// filter columns are never ambiguous. Only schema identifiers become SQL.
    fn add_joins(&self, stmt: &mut SelectStatement) {
        if let Some(relation) = self.pivot
            && let Some(pivot) = relation.pivot
        {
            let mut on = Cond::all().add(
                Expr::col((pivot.table(), pivot.remote.name)).equals((relation.remote.table, relation.remote.name)),
            );
            for eq in relation.pivot_fixed() {
                on = on.add(Expr::col((eq.column.table, eq.column.name)).eq(eq.sql()));
            }
            stmt.inner_join(pivot.table(), on);
        }
        for relation in &self.joins {
            let (local, remote) = (relation.local, relation.remote);
            // A fixed condition belongs to the ON: a row whose related row is of another type
            // has no related row (NULL), as with a missing one.
            let mut on = Cond::all().add(Expr::col((relation.name, remote.name)).equals((local.table, local.name)));
            for eq in relation.remote_fixed() {
                on = on.add(Expr::col((relation.name, eq.column.name)).eq(eq.sql()));
            }
            stmt.join_as(JoinType::LeftJoin, remote.table, relation.name, on);
        }
    }

    fn add(&mut self, expr: Expr, text: String) {
        self.cond = std::mem::replace(&mut self.cond, Cond::all()).add(expr);
        self.conditions.push(text);
    }

    /// A column of the table, or of the joined pivot table.
    fn check(&self, column: Column, op: &str) -> Result<(), Halt> {
        let pivot = self
            .pivot
            .and_then(|r| r.pivot)
            .is_some_and(|p| p.table() == column.table);
        if pivot { Ok(()) } else { self.check_own(column, op) }
    }

    fn check_own(&self, column: Column, op: &str) -> Result<(), Halt> {
        if self.table.contains(&column) {
            Ok(())
        } else {
            Err(Halt::internal(format!("{op}: {} is not a column of {}", column.qualified(), self.table.name)))
        }
    }

    /// A value from code for `column` (of the table or the joined pivot).
    fn typed(&self, op: &str, column: Column, value: &Value) -> Result<crate::value::SqlValue, Halt> {
        self.check(column, op)?;
        code_value(op, column, value)
    }
}
