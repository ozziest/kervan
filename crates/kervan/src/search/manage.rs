//! Index management for `BuiltApp`: create, reindex and check (`kervan search ...`).

use serde_json::Value;

use super::{SearchError, SearchIndex, SearchRuntime};
use crate::db::Db;
use crate::query::{Order, SelectQuery};

/// Rows read and sent per step of a reindex.
const CHUNK: u64 = 500;

/// `kervan search create`: every index the app uses exists afterwards (existing ones untouched).
pub(crate) async fn create(search: &SearchRuntime, indexes: &[SearchIndex]) -> Result<(), SearchError> {
    for index in indexes {
        search.engine().ensure_index(index).await?;
    }
    Ok(())
}

/// `kervan search reindex <name>`: fills a new copy of the index from the database (primary key
/// order, `CHUNK` rows at a time, soft-deleted rows left out) and swaps it in at the end.
/// Returns the number of documents written.
///
/// Searches use the old index until the swap. A write that is synced while the copy is filled
/// may be missing from it if its row was already read; run reindex when writes are quiet, or
/// run it again.
pub(crate) async fn reindex(search: &SearchRuntime, db: &Db, index: &SearchIndex) -> Result<u64, SearchError> {
    let engine = search.engine();
    let target = engine.begin_rebuild(index).await?;
    let pk = index.table.primary_key;
    let mut last: Option<Value> = None;
    let mut written = 0;
    loop {
        let mut query = SelectQuery::new(index.table);
        let failed = |e: crate::error::Halt| SearchError::Rejected(format!("cannot read `{}`: {e}", index.table.name));
        if let Some(column) = index.soft_delete {
            query.where_null(column).map_err(failed)?;
        }
        if let Some(after) = &last {
            query.where_greater(pk, after.clone()).map_err(failed)?;
        }
        query.order_by(pk, Order::Asc).map_err(failed)?;
        query.limit(CHUNK);
        let rows = db.all(&query).await.map_err(failed)?;
        let Some(tail) = rows.last() else { break };
        last = Some(index.id_of(tail)?);
        let docs = rows
            .iter()
            .map(|row| index.document(row))
            .collect::<Result<Vec<_>, _>>()?;
        engine.rebuild_upsert(index, &target, &docs).await?;
        written += docs.len() as u64;
        if (rows.len() as u64) < CHUNK {
            break;
        }
    }
    engine.finish_rebuild(index, &target).await?;
    Ok(written)
}

/// `kervan search check`: one line per difference between definitions and the engine.
pub(crate) async fn check(search: &SearchRuntime, indexes: &[SearchIndex]) -> Result<Vec<String>, SearchError> {
    let mut problems = Vec::new();
    for index in indexes {
        for problem in search.engine().check(index).await? {
            problems.push(format!("{}: {problem}", index.name));
        }
    }
    Ok(problems)
}
