//! Building a `Scope`: one condition, then `and` / `or` / `any` / `every` to join them.
//!
//! Nothing is checked here: the builders return a `Scope`, not a `Result`, so a scope reads like
//! the rule it states. Columns and values are checked when the scope is applied to its table;
//! a mistake is a 500 that names it.

use serde_json::Value;

use super::{Arg, Kind, Node, Scope};
use crate::query::{Connector, Op};
use crate::schema::{Column, Relation};

impl Scope {
    /// Every row (no condition).
    pub fn all() -> Self {
        Self { kind: Kind::All }
    }

    /// No row: lists are empty, every item is a 404.
    pub fn none() -> Self {
        Self { kind: Kind::Nothing }
    }

    /// `column = value` (`IS NULL` for `null`).
    pub fn where_eq(column: Column, value: impl Into<Value>) -> Self {
        match value.into() {
            Value::Null => Self::where_null(column),
            value => cond(column, Op::Eq, Arg::One(value)),
        }
    }

    /// `column <> value` (`IS NOT NULL` for `null`). Like SQL, a row whose `column` is `NULL` is
    /// not let through; add `.or(Scope::where_null(column))` for those.
    pub fn where_ne(column: Column, value: impl Into<Value>) -> Self {
        match value.into() {
            Value::Null => Self::where_not_null(column),
            value => cond(column, Op::NotEq, Arg::One(value)),
        }
    }

    /// `column > value`.
    pub fn where_gt(column: Column, value: impl Into<Value>) -> Self {
        cond(column, Op::Gt, Arg::One(value.into()))
    }

    /// `column >= value`.
    pub fn where_gte(column: Column, value: impl Into<Value>) -> Self {
        cond(column, Op::Gte, Arg::One(value.into()))
    }

    /// `column < value`.
    pub fn where_lt(column: Column, value: impl Into<Value>) -> Self {
        cond(column, Op::Lt, Arg::One(value.into()))
    }

    /// `column <= value`.
    pub fn where_lte(column: Column, value: impl Into<Value>) -> Self {
        cond(column, Op::Lte, Arg::One(value.into()))
    }

    /// `column BETWEEN from AND to` (both ends included).
    pub fn where_between(column: Column, from: impl Into<Value>, to: impl Into<Value>) -> Self {
        cond(column, Op::Between, Arg::Two(from.into(), to.into()))
    }

    /// `column NOT BETWEEN from AND to`.
    pub fn where_not_between(column: Column, from: impl Into<Value>, to: impl Into<Value>) -> Self {
        cond(column, Op::NotBetween, Arg::Two(from.into(), to.into()))
    }

    /// `column IN (values)`; an empty list is `none()`.
    pub fn where_in<V: Into<Value>>(column: Column, values: impl IntoIterator<Item = V>) -> Self {
        let values: Vec<Value> = values.into_iter().map(Into::into).collect();
        if values.is_empty() {
            return Self::none();
        }
        cond(column, Op::In, Arg::Many(values))
    }

    /// `column NOT IN (values)`; an empty list is `all()`. A `null` in the list is a 500: SQL's
    /// `NOT IN` with a `NULL` lets no row through.
    pub fn where_not_in<V: Into<Value>>(column: Column, values: impl IntoIterator<Item = V>) -> Self {
        let values: Vec<Value> = values.into_iter().map(Into::into).collect();
        if values.is_empty() {
            return Self::all();
        }
        cond(column, Op::NotIn, Arg::Many(values))
    }

    /// `column IS NULL`.
    pub fn where_null(column: Column) -> Self {
        cond(column, Op::Null, Arg::None)
    }

    /// `column IS NOT NULL`.
    pub fn where_not_null(column: Column) -> Self {
        cond(column, Op::NotNull, Arg::None)
    }

    /// `column LIKE pattern`, on a text column. As in `?q=`, only `*` is a wildcard: `%`, `_`
    /// and `\` match themselves. `"*@example.com"` is every address at that domain.
    pub fn where_like(column: Column, pattern: impl Into<String>) -> Self {
        cond(column, Op::Like, Arg::One(Value::String(pattern.into())))
    }

    /// `column NOT LIKE pattern` (`*` is the wildcard).
    pub fn where_not_like(column: Column, pattern: impl Into<String>) -> Self {
        cond(column, Op::NotLike, Arg::One(Value::String(pattern.into())))
    }

    /// Case-insensitive `LIKE` (`*` is the wildcard). PostgreSQL and MySQL; on SQLite a 500.
    pub fn where_ilike(column: Column, pattern: impl Into<String>) -> Self {
        cond(column, Op::ILike, Arg::One(Value::String(pattern.into())))
    }

    /// Case-insensitive `NOT LIKE`. PostgreSQL and MySQL; on SQLite a 500.
    pub fn where_not_ilike(column: Column, pattern: impl Into<String>) -> Self {
        cond(column, Op::NotILike, Arg::One(Value::String(pattern.into())))
    }

    /// `column IN (SELECT select FROM <select's table> WHERE filter)`: the rows whose `column`
    /// is one of the values `select` has in the rows of its table that `filter` lets through.
    /// One SQL statement: the inner query runs inside the outer one.
    ///
    /// `filter` is a scope on `select`'s table, written here: that table's own row scope is
    /// **not** added (nothing is added that you did not write), nor its soft delete; write
    /// `Scope::where_null(DELETED_AT)` in `filter` if deleted rows must not count.
    /// `filter = none()` is `none()`; `filter = all()` reads every row of that table.
    ///
    /// ```
    /// # use kervan::schema::{Column, ColumnType};
    /// # const DEPARTMENT_ID: Column = Column::new("shifts", "department_id", ColumnType::BigInt);
    /// # const DEPT_ID: Column = Column::new("departments", "id", ColumnType::BigInt);
    /// # const MANAGER_ID: Column = Column::new("departments", "manager_id", ColumnType::BigInt);
    /// # use kervan::scope::Scope;
    /// // shifts.department_id IN (SELECT departments.id FROM departments WHERE departments.manager_id = 7)
    /// let managed = Scope::where_in_select(DEPARTMENT_ID, DEPT_ID, Scope::where_eq(MANAGER_ID, 7));
    /// ```
    pub fn where_in_select(column: Column, select: Column, filter: Scope) -> Self {
        if filter.is_none() {
            return Self::none();
        }
        node(Node::Select { column, negated: false, select, filter: Box::new(filter) })
    }

    /// The fixed conditions of a relation ([`Relation::where_eq`]), as a scope:
    /// `audiences.target_type = 'activities'`. `all()` when it has none. Meant as the filter of
    /// a [`Scope::where_in_select`] that reads the relation's shared table, so the inner query
    /// sees only this relation's rows:
    ///
    /// ```
    /// # use kervan::schema::{Column, ColumnType, Relation};
    /// # const ACTIVITIES_ID: Column = Column::new("activities", "id", ColumnType::BigInt);
    /// # const TARGET_ID: Column = Column::new("audiences", "target_id", ColumnType::BigInt);
    /// # const TARGET_TYPE: Column = Column::new("audiences", "target_type", ColumnType::Text);
    /// # const DEPARTMENT_ID: Column = Column::new("audiences", "department_id", ColumnType::BigInt);
    /// # const AUDIENCES: Relation = Relation::has_many("audiences", ACTIVITIES_ID, TARGET_ID).where_eq(TARGET_TYPE, "activities");
    /// # use kervan::scope::Scope;
    /// // activities.id IN (SELECT audiences.target_id FROM audiences
    /// //   WHERE audiences.target_type = 'activities' AND audiences.department_id IN (3, 4))
    /// let mine = Scope::where_in_select(ACTIVITIES_ID, TARGET_ID, Scope::fixed(AUDIENCES).and_in(DEPARTMENT_ID, [3, 4]));
    /// ```
    ///
    /// All of the relation's conditions, on whichever table they are: for a `through` relation
    /// with both `.where_eq(..)` and `.pivot_where_eq(..)` they are on two tables, and a
    /// `where_in_select` reads one (a 500 that names the column otherwise).
    pub fn fixed(relation: Relation) -> Self {
        Self::every(
            relation
                .fixed
                .iter()
                .map(|eq| Self::where_eq(eq.column, eq.json())),
        )
    }

    /// `column NOT IN (SELECT ..)`: the rows whose `column` is none of those values. Rows where
    /// `select` is `NULL` are left out of the inner query (`select IS NOT NULL` is added), since
    /// one `NULL` there would make SQL's `NOT IN` let no row through. `filter = none()` is `all()`.
    pub fn where_not_in_select(column: Column, select: Column, filter: Scope) -> Self {
        if filter.is_none() {
            return Self::all();
        }
        node(Node::Select { column, negated: true, select, filter: Box::new(filter) })
    }

    /// Rows that every scope lets through (AND). An empty list is `all()`.
    pub fn every(scopes: impl IntoIterator<Item = Scope>) -> Self {
        scopes.into_iter().fold(Self::all(), Self::and)
    }

    /// Rows that at least one scope lets through (OR). An empty list is `none()`.
    ///
    /// ```
    /// # use kervan::prelude::*;
    /// # use kervan::auth;
    /// # type AppState = ();
    /// # mod shifts {
    /// #     use kervan::schema::{Column, ColumnType};
    /// #     pub const EMPLOYEE_ID: Column = Column::new("shifts", "employee_id", ColumnType::BigInt);
    /// #     pub const DEPARTMENT_ID: Column = Column::new("shifts", "department_id", ColumnType::BigInt);
    /// # }
    /// # mod departments {
    /// #     use kervan::schema::{Column, ColumnType};
    /// #     pub const ID: Column = Column::new("departments", "id", ColumnType::BigInt);
    /// #     pub const MANAGER_ID: Column = Column::new("departments", "manager_id", ColumnType::BigInt);
    /// # }
    /// /// My own shifts, OR every shift of a department I manage. One SQL statement:
    /// /// shifts.employee_id = 7 OR shifts.department_id IN
    /// ///   (SELECT departments.id FROM departments WHERE departments.manager_id = 7)
    /// async fn visible_shifts(ctx: ScopeCtx<AppState>) -> ScopeResult {
    ///     let me = auth::caller(&ctx.req)?.user_id_i64()?;
    ///     Ok(Scope::any([
    ///         Scope::where_eq(shifts::EMPLOYEE_ID, me),
    ///         Scope::where_in_select(shifts::DEPARTMENT_ID, departments::ID, Scope::where_eq(departments::MANAGER_ID, me)),
    ///     ]))
    /// }
    /// ```
    pub fn any(scopes: impl IntoIterator<Item = Scope>) -> Self {
        scopes.into_iter().fold(Self::none(), Self::or)
    }

    /// `self AND other`. `none()` on either side is `none()`; `all()` is left out.
    pub fn and(self, other: Scope) -> Self {
        match (self.kind, other.kind) {
            (Kind::Nothing, _) | (_, Kind::Nothing) => Self::none(),
            (Kind::All, kind) | (kind, Kind::All) => Self { kind },
            (Kind::Node(a), Kind::Node(b)) => node(join(Connector::And, a, b)),
        }
    }

    /// `self OR other`. `all()` on either side is `all()`; `none()` is left out.
    ///
    /// ```
    /// # use kervan::scope::Scope;
    /// # mod posts {
    /// #     use kervan::schema::{Column, ColumnType};
    /// #     pub const PUBLISHED: Column = Column::new("posts", "published", ColumnType::Boolean);
    /// #     pub const USER_ID: Column = Column::new("posts", "user_id", ColumnType::BigInt);
    /// #     pub const TEAM_ID: Column = Column::new("posts", "team_id", ColumnType::BigInt);
    /// #     pub const CREATED_AT: Column = Column::new("posts", "created_at", ColumnType::Timestamp);
    /// # }
    /// # let _ =
    /// // published = true OR user_id = 7
    /// Scope::where_eq(posts::PUBLISHED, true).or(Scope::where_eq(posts::USER_ID, 7))
    /// # ; let _ =
    ///
    /// // team_id = 3 AND (user_id = 7 OR (published = true AND created_at >= '2026-01-01T00:00:00Z'))
    /// Scope::where_eq(posts::TEAM_ID, 3).and(Scope::any([
    ///     Scope::where_eq(posts::USER_ID, 7),
    ///     Scope::where_eq(posts::PUBLISHED, true).and(Scope::where_gte(posts::CREATED_AT, "2026-01-01T00:00:00Z")),
    /// ]))
    /// # ;
    /// ```
    pub fn or(self, other: Scope) -> Self {
        match (self.kind, other.kind) {
            (Kind::All, _) | (_, Kind::All) => Self::all(),
            (Kind::Nothing, kind) | (kind, Kind::Nothing) => Self { kind },
            (Kind::Node(a), Kind::Node(b)) => node(join(Connector::Or, a, b)),
        }
    }

    /// Adds `AND column = value`.
    pub fn and_eq(self, column: Column, value: impl Into<Value>) -> Self {
        self.and(Self::where_eq(column, value))
    }

    /// Adds `AND column IN (values)`; an empty list makes it `none()`.
    pub fn and_in<V: Into<Value>>(self, column: Column, values: impl IntoIterator<Item = V>) -> Self {
        self.and(Self::where_in(column, values))
    }

    /// Whether this scope lets every row through.
    pub fn is_all(&self) -> bool {
        self.kind == Kind::All
    }

    /// Whether this scope lets no row through.
    pub fn is_none(&self) -> bool {
        self.kind == Kind::Nothing
    }
}

fn cond(column: Column, op: Op, arg: Arg) -> Scope {
    node(Node::Cond(column, op, arg))
}

fn node(node: Node) -> Scope {
    Scope { kind: Kind::Node(node) }
}

/// `a <connector> b`, with a group of the same connector opened up: `(a AND b) AND c` is one
/// group of three, so the SQL and `--explain` stay flat.
fn join(connector: Connector, a: Node, b: Node) -> Node {
    let mut items = Vec::new();
    for n in [a, b] {
        match n {
            Node::Group(c, inner) if c == connector => items.extend(inner),
            other => items.push(other),
        }
    }
    Node::Group(connector, items)
}
