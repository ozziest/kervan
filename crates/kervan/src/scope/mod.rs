//! Row scopes: which rows of a table a client may see.
//!
//! A scope is one `async fn` per table, written by you and stated once with
//! `api.scope(&posts::TABLE, own_posts)`. Kervan adds what it returns to every query it makes for
//! a client on that table: the list, show, update, patch, delete and force delete endpoints, the
//! search endpoints, the includes (`?with=`) and the parent checks of nested routes. A row outside
//! the scope is a 404, as if it did not exist.
//!
//! ```ignore
//! /// A user sees and changes only their own posts; an admin sees every post.
//! async fn own_posts(ctx: ScopeCtx<AppState>) -> ScopeResult {
//!     let user = ctx.req.extension::<CurrentUser>()
//!         .ok_or_else(|| ApiError::unauthorized("auth.required", "Unauthorized"))?;
//!     if user.is_admin {
//!         return Ok(Scope::all());
//!     }
//!     Ok(Scope::where_eq(posts::USER_ID, user.id))
//! }
//!
//! api.scope(&posts::TABLE, own_posts);
//! ```
//!
//! A scope is a condition tree, like a client's `?q=`: every operator, `and` / `or` groups at
//! any depth, and `where_in_select` for "the ids another table names" in the same SQL statement.
//!
//! What a scope does not touch:
//! - **Inserts and upserts.** The scope only narrows queries. Who may write which values is a
//!   `before_insert` hook. An upsert on a scoped table states that with `.unscoped("why")`
//!   (KERVAN-E084), because the row it overwrites is found by its unique key, not by a query.
//! - **Your own queries.** Hooks, jobs, seeds and commands that use `ctx.db` or the database
//!   directly are application code: no scope is added there.
//!
//! The scope becomes part of the query it narrows; it adds no query of its own. The function may
//! still read the database (`ctx.db`) itself, which is one more round trip.

mod apply;
mod build;
mod engine;
mod registry;
#[cfg(test)]
mod tests;

pub(crate) use registry::{PendingScope, Scopes};

use serde_json::Value;

use crate::db::Db;
use crate::error::Halt;
use crate::http::Request;
use crate::query::{Connector, Op};
use crate::schema::{Column, Table};

/// What a scope function returns.
pub type ScopeResult = Result<Scope, Halt>;

/// The context of a scope function: the request (who is asking), the database and the app state.
pub struct ScopeCtx<S> {
    pub req: Request,
    pub db: Db,
    pub state: std::sync::Arc<S>,
    /// The table the scope is for.
    pub table: &'static Table,
}

/// The rows a client may see: every row, none, or the rows a condition tree lets through.
///
/// ```
/// # use kervan::schema::{Column, ColumnType};
/// # const USER_ID: Column = Column::new("posts", "user_id", ColumnType::BigInt);
/// # const TEAM_ID: Column = Column::new("posts", "team_id", ColumnType::BigInt);
/// # const TEAM_PK: Column = Column::new("teams", "id", ColumnType::BigInt);
/// # const LEAD_ID: Column = Column::new("teams", "lead_id", ColumnType::BigInt);
/// use kervan::scope::Scope;
/// let own = Scope::where_eq(USER_ID, 7);                           // user_id = 7
/// let teams = Scope::where_in(TEAM_ID, [1, 2, 3]);                  // team_id IN (1, 2, 3)
/// let both = Scope::where_eq(USER_ID, 7).and_in(TEAM_ID, [1, 2]);  // user_id = 7 AND team_id IN (1, 2)
/// // user_id = 7 OR team_id IN (SELECT teams.id FROM teams WHERE teams.lead_id = 7)
/// let mine_or_led = Scope::any([
///     Scope::where_eq(USER_ID, 7),
///     Scope::where_in_select(TEAM_ID, TEAM_PK, Scope::where_eq(LEAD_ID, 7)),
/// ]);
/// let admin = Scope::all();
/// let nobody = Scope::none();
/// ```
///
/// Conditions are on the scope's own table (a `where_in_select` filter on the table it reads). A
/// column of another table, or a value that does not fit its column, is a 500 that names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scope {
    kind: Kind,
}

// A `Node` is a few words; scopes are small and made once per request, so no box.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    All,
    Nothing,
    Node(Node),
}

/// One node of the tree. `All` and `Nothing` never appear inside one: `and` / `or` fold them.
#[derive(Debug, Clone, PartialEq)]
enum Node {
    /// `column op arg`.
    Cond(Column, Op, Arg),
    /// `column [NOT] IN (SELECT select FROM select.table WHERE filter)`.
    Select { column: Column, negated: bool, select: Column, filter: Box<Scope> },
    /// Two or more nodes joined by one connector.
    Group(Connector, Vec<Node>),
}

/// The value of a condition, as the developer gave it; checked against the column when applied.
#[derive(Debug, Clone, PartialEq)]
enum Arg {
    None,
    One(Value),
    Many(Vec<Value>),
    Two(Value, Value),
}

/// Runs the scope of `table`, if it has one, for this request.
pub(crate) async fn resolve(
    scopes: &Scopes,
    table: &'static str,
    req: &Request,
    db: &Db,
) -> Result<Option<Scope>, Halt> {
    match scopes.get(table) {
        None => Ok(None),
        Some(scope) => scope.run(req, db).await.map(Some),
    }
}
