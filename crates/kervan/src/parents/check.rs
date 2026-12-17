use sea_query::{Expr, ExprTrait, Func, Query};
use serde_json::Value;

use super::Parent;
use crate::db::Db;
use crate::error::Halt;
use crate::handlers::{parse_param, unacceptable_param};
use crate::http::Request;
use crate::schema::Column;
use crate::value::to_typed;

/// The innermost parent's link: `posts.user_id = 7`. Reads filter on it, insert sets it.
#[derive(Debug, Clone)]
pub(crate) struct ParentLink {
    pub column: Column,
    pub value: Value,
}

/// Checks every parent, outermost first:
/// `SELECT COUNT(*) FROM users WHERE users.id = {user_id} [AND deleted_at IS NULL]`, and for an
/// inner parent also `AND posts.user_id = {user_id}` (it must belong to the outer one).
/// A missing parent is `404 "The item is not found on <table>."`.
///
/// Only schema identifiers become SQL; URL values are bound parameters of the column type.
/// Build checks guarantee `param` and `link` are set (`KERVAN-E018`).
pub(crate) async fn check(
    db: &Db,
    req: &Request,
    parents: &[Parent],
    scopes: &crate::scope::Scopes,
) -> Result<Option<ParentLink>, Halt> {
    let mut outer: Option<ParentLink> = None;
    for parent in parents {
        let (Some(param), Some(link)) = (parent.param, parent.link) else {
            return Err(Halt::internal("parent without param or link passed the build checks"));
        };
        let value = parse_param(req, param, parent.key)?;
        let typed = to_typed(parent.key, &value).map_err(|_| unacceptable_param(param))?;
        let key = parent.key;
        let mut stmt = Query::select();
        stmt.expr(Func::count(Expr::val(1)))
            .from(key.table)
            .and_where(Expr::col((key.table, key.name)).eq(typed));
        if let Some(column) = parent.soft_delete {
            stmt.and_where(Expr::col((column.table, column.name)).is_null());
        }
        if let Some(outer) = &outer {
            let typed = to_typed(outer.column, &outer.value).map_err(|e| {
                Halt::internal(format!("parent value does not fit {}: {}", outer.column.qualified(), e.message()))
            })?;
            stmt.and_where(Expr::col((outer.column.table, outer.column.name)).eq(typed));
        }
        // The parent table's row scope: a parent the client may not see is a 404 too.
        if let Some(row_scope) = scopes.get(key.table)
            && let Some((condition, _)) = row_scope
                .run(req, db)
                .await?
                .condition(row_scope.table, db.backend())?
        {
            stmt.cond_where(condition);
        }
        if db.fetch_count(&stmt).await? == 0 {
            return Err(crate::handlers::not_found_on(key.table).into());
        }
        outer = Some(ParentLink { column: link, value });
    }
    Ok(outer)
}

/// `--explain` detail: `users.id = {user_id} · posts.id = {post_id} AND posts.user_id = {user_id}`.
pub(crate) fn describe(parents: &[Parent]) -> String {
    let mut parts = Vec::new();
    let mut outer: Option<(Column, &str)> = None;
    for parent in parents {
        let param = parent.param.unwrap_or("?");
        let mut part = format!("{} = {{{param}}}", parent.key.qualified());
        if let Some(column) = parent.soft_delete {
            part.push_str(&format!(" AND {} IS NULL", column.qualified()));
        }
        if let Some((column, outer_param)) = outer {
            part.push_str(&format!(" AND {} = {{{outer_param}}}", column.qualified()));
        }
        parts.push(part);
        outer = parent.link.map(|link| (link, param));
    }
    parts.join(" · ")
}
