use sea_query::{Expr, ExprTrait, Func, Query};

use crate::db::Db;
use crate::error::{ApiError, Halt};
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::Relation;
use crate::value::to_typed;

/// `must_exist`: for each `has_one` relation whose foreign key is set (not null) in the
/// form, the row it points at must exist. Missing ones are reported together:
/// `400`, code `validation`, with a `reference` message on `user_id`.
///
/// The queries run one after another (a transaction is one connection). Only schema
/// identifiers become SQL; the value is a bound parameter of the remote column's type.
pub async fn check_references(db: &Db, relations: &[Relation], form: &Record) -> Result<(), Halt> {
    let mut errors = Vec::new();
    for relation in relations {
        let Some(value) = form.get(relation.local).filter(|v| !v.is_null()) else {
            continue;
        };
        // The form was type-checked against the local column; a value the remote column type
        // cannot hold cannot exist there either.
        let found = match to_typed(relation.remote, value) {
            Ok(typed) => {
                let remote = relation.remote;
                let mut stmt = Query::select();
                stmt.expr(Func::count(Expr::val(1)))
                    .from(remote.table)
                    .and_where(Expr::col((remote.table, remote.name)).eq(typed));
                db.fetch_count(&stmt).await? > 0
            }
            Err(_) => false,
        };
        if !found {
            errors.push((
                relation.local.name.to_string(),
                vec![Message::new("reference").with("field", relation.local.name)],
            ));
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(ApiError::validation(errors).into()) }
}
