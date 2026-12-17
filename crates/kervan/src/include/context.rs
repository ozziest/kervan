use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::query::SelectQuery;

/// An include's `before_query`: the query of the related rows, before Kervan adds its own
/// conditions (the parents' keys, soft delete, `where_eq`, order, limit). The hook can only
/// narrow it; it runs once per request, and only when the client asked for this relation.
///
/// There is no app state here. Who is asking comes from the request: a middleware checks the
/// session once and puts the result there, and the hook reads it:
///
/// ```ignore
/// // middleware: req.insert_extension(CurrentUser { id, tenant_id, roles });
/// async fn visible_comments(mut ctx: IncludeQuery) -> HookResult<IncludeQuery> {
///     let user = ctx.req.extension::<CurrentUser>().ok_or_else(|| Halt::new(401, "Login required"))?;
///     ctx.query.where_eq(comments::TENANT_ID, user.tenant_id)?;
///     Ok(ctx)
/// }
/// ```
pub struct IncludeQuery {
    pub req: Request,
    pub db: Db,
    /// The relation's name (`comments` for `?with=comments`).
    pub include: &'static str,
    /// Starts with no conditions, on the related table.
    pub query: SelectQuery,
}

impl Detach for IncludeQuery {
    fn detach(&self) -> Self {
        Self { req: self.req.clone(), db: self.db.detached(), include: self.include, query: self.query.clone() }
    }
}
