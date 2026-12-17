//! Writes that give the stored row back. SQLite and PostgreSQL say `RETURNING *`; MySQL has no
//! RETURNING, so `mysql_write.rs` writes and then reads the row in the same transaction.

#[cfg(feature = "mysql")]
use super::Backend;
use super::Db;
use crate::error::Halt;
use crate::etag::WriteGuard;
use crate::query::{SelectQuery, write};
use crate::record::Record;
use crate::schema::{Column, Table};
use crate::value::SqlValue;

impl Db {
    /// `INSERT` → the stored row.
    pub(crate) async fn insert_row(&self, table: &'static Table, form: &Record) -> Result<Record, Halt> {
        #[cfg(feature = "mysql")]
        if self.backend() == Backend::MySql {
            return self.mysql_insert(table, form).await;
        }
        let mut stmt = write::insert(table, form)?;
        stmt.returning(write::returning_all(table));
        self.fetch_rows(&stmt, table)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Halt::internal("INSERT .. RETURNING returned no row"))
    }

    /// `UPDATE .. WHERE pk = id` → the stored row, `None` when no row has that id (or, with a
    /// conditional guard, no longer has the expected version). With an empty form nothing is
    /// written and the current row is read.
    pub(crate) async fn update_row(
        &self,
        table: &'static Table,
        id: &SqlValue,
        form: &Record,
        guard: &WriteGuard,
    ) -> Result<Option<Record>, Halt> {
        let Some(mut stmt) = write::update(table, id, form, guard)? else {
            return Ok(self
                .fetch_rows(&write::by_pk(table, id), table)
                .await?
                .into_iter()
                .next());
        };
        #[cfg(feature = "mysql")]
        if self.backend() == Backend::MySql {
            return self.mysql_update(table, id, form, guard).await;
        }
        stmt.returning(write::returning_all(table));
        Ok(self.fetch_rows(&stmt, table).await?.into_iter().next())
    }

    /// Soft delete → the stored row, `None` when the row is gone, already soft-deleted, or (with
    /// a conditional guard) no longer has the expected version.
    pub(crate) async fn soft_delete_row(
        &self,
        table: &'static Table,
        id: &SqlValue,
        column: Column,
        now: &str,
        guard: &WriteGuard,
    ) -> Result<Option<Record>, Halt> {
        #[cfg(feature = "mysql")]
        if self.backend() == Backend::MySql {
            return self.mysql_soft_delete(table, id, column, now, guard).await;
        }
        let mut stmt = write::soft_delete(table, id, column, now, guard)?;
        stmt.returning(write::returning_all(table));
        Ok(self.fetch_rows(&stmt, table).await?.into_iter().next())
    }

    /// Insert, or update the row whose `conflict` columns equal the form's → the stored row, and
    /// whether it existed before. `keep` columns are not changed on an existing row.
    pub(crate) async fn upsert_row(
        &self,
        table: &'static Table,
        form: &Record,
        conflict: &[Column],
        keep: &[Column],
    ) -> Result<(Record, bool), Halt> {
        #[cfg(feature = "mysql")]
        if self.backend() == Backend::MySql {
            return self.mysql_upsert(table, form, conflict, keep).await;
        }
        let mut existing = SelectQuery::new(table);
        for column in conflict {
            existing.where_eq(*column, form.get(*column).cloned().unwrap_or_default())?;
        }
        let existed = self.exists(&existing).await?;
        let mut stmt = write::upsert(table, form, conflict, keep)?;
        stmt.returning(write::returning_all(table));
        let row = self.fetch_rows(&stmt, table).await?.into_iter().next();
        let row = row.ok_or_else(|| Halt::internal("INSERT .. ON CONFLICT .. RETURNING returned no row"))?;
        Ok((row, existed))
    }
}
