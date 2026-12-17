//! `Store::table(SESSIONS)`: a table the app creates, named column by column.

use sea_query::{Expr, ExprTrait, Query};
use serde_json::Value;

use super::{Entry, Kind};
use crate::db::Db;
use crate::error::Halt;
use crate::query::SelectQuery;
use crate::record::Record;
use crate::schema::{Column, Table};
use crate::value::{format_timestamp, parse_timestamp, to_typed};

/// The sessions table of a `Store::table(..)`, every column written out:
///
/// ```ignore
/// pub const SESSIONS: SessionTable = SessionTable {
///     table: &auth_sessions::TABLE,
///     user_id: auth_sessions::USER_ID,       // the users primary key's type
///     kind: auth_sessions::KIND,             // text: session, access, refresh, reset, verify, api_key
///     token_hash: auth_sessions::TOKEN_HASH, // text, unique: 64 hex characters
///     family: auth_sessions::FAMILY,         // text: what one sign-in issued
///     label: auth_sessions::LABEL,           // nullable text: an API key's name
///     created_at: auth_sessions::CREATED_AT, // timestamp
///     expires_at: auth_sessions::EXPIRES_AT, // nullable timestamp
///     used_at: auth_sessions::USED_AT,       // nullable timestamp
/// };
/// ```
///
/// `Api::build()` checks that each column is in the table and has a fitting type (`KERVAN-E074`).
#[derive(Clone, Copy, Debug)]
pub struct SessionTable {
    pub table: &'static Table,
    pub user_id: Column,
    pub kind: Column,
    pub token_hash: Column,
    pub family: Column,
    pub label: Column,
    pub created_at: Column,
    pub expires_at: Column,
    pub used_at: Column,
}

fn typed(column: Column, value: impl Into<Value>) -> Result<sea_query::Value, Halt> {
    to_typed(column, &value.into())
        .map_err(|e| Halt::internal(format!("auth store value for {} is invalid: {}", column.qualified(), e.message())))
}

fn col(column: Column) -> Expr {
    Expr::col((column.table, column.name))
}

impl SessionTable {
    /// Every column, for the startup check.
    pub(crate) fn columns(&self) -> [(&'static str, Column); 8] {
        [
            ("user_id", self.user_id),
            ("kind", self.kind),
            ("token_hash", self.token_hash),
            ("family", self.family),
            ("label", self.label),
            ("created_at", self.created_at),
            ("expires_at", self.expires_at),
            ("used_at", self.used_at),
        ]
    }

    pub(super) async fn insert(&self, db: &Db, entry: &Entry) -> Result<(), Halt> {
        let mut row = Record::new()
            .with(self.user_id, entry.user_id.clone())
            .with(self.kind, entry.kind.as_str())
            .with(self.token_hash, entry.hash.clone())
            .with(self.family, entry.family.clone())
            .with(self.created_at, format_timestamp(&entry.created_at));
        if let Some(label) = &entry.label {
            row.set(self.label, label.clone());
        }
        if let Some(at) = &entry.expires_at {
            row.set(self.expires_at, format_timestamp(at));
        }
        db.insert(self.table, &row).await?;
        Ok(())
    }

    fn entry(&self, row: &Record) -> Result<Entry, Halt> {
        let text = |column: Column| row.opt_str(column).map(|v| v.map(str::to_string));
        let time = |column: Column| -> Result<Option<chrono::DateTime<chrono::Utc>>, Halt> {
            match row.opt_str(column)? {
                None => Ok(None),
                Some(t) => parse_timestamp(t)
                    .map(Some)
                    .ok_or_else(|| Halt::internal(format!("{} holds a time Kervan cannot read", column.qualified()))),
            }
        };
        let kind_text = row.require_str(self.kind)?;
        Ok(Entry {
            kind: Kind::parse(kind_text)
                .ok_or_else(|| Halt::internal(format!("{} holds an unknown kind", self.kind.qualified())))?,
            hash: row.require_str(self.token_hash)?.to_string(),
            user_id: row.get(self.user_id).cloned().unwrap_or(Value::Null),
            family: row.require_str(self.family)?.to_string(),
            label: text(self.label)?,
            created_at: time(self.created_at)?
                .ok_or_else(|| Halt::internal(format!("{} is empty", self.created_at.qualified())))?,
            expires_at: time(self.expires_at)?,
            used_at: time(self.used_at)?,
        })
    }

    pub(super) async fn find(&self, db: &Db, kind: Kind, hash: &str) -> Result<Option<Entry>, Halt> {
        let mut query = SelectQuery::new(self.table);
        query.where_eq(self.token_hash, hash)?;
        query.where_eq(self.kind, kind.as_str())?;
        db.first(&query)
            .await?
            .map(|row| self.entry(&row))
            .transpose()
    }

    /// `UPDATE .. SET used_at = now WHERE token_hash = $1 AND kind = $2 AND used_at IS NULL`:
    /// one row changed means this request used it first.
    pub(super) async fn consume(&self, db: &Db, kind: Kind, hash: &str) -> Result<bool, Halt> {
        let mut stmt = Query::update();
        stmt.table(self.table.name)
            .value(self.used_at.name, Expr::val(typed(self.used_at, format_timestamp(&crate::value::now()))?))
            .and_where(col(self.token_hash).eq(typed(self.token_hash, hash)?))
            .and_where(col(self.kind).eq(typed(self.kind, kind.as_str())?))
            .and_where(col(self.used_at).is_null());
        Ok(db.execute(&stmt).await? == 1)
    }

    pub(super) async fn delete_family(&self, db: &Db, family: &str) -> Result<(), Halt> {
        let mut stmt = Query::delete();
        stmt.from_table(self.table.name)
            .and_where(col(self.family).eq(typed(self.family, family)?));
        db.execute(&stmt).await?;
        Ok(())
    }

    pub(super) async fn delete_user(&self, db: &Db, user_id: &Value, kinds: &[Kind]) -> Result<(), Halt> {
        let kinds: Vec<sea_query::Value> = kinds
            .iter()
            .map(|k| typed(self.kind, k.as_str()))
            .collect::<Result<_, _>>()?;
        let mut stmt = Query::delete();
        stmt.from_table(self.table.name)
            .and_where(col(self.user_id).eq(typed(self.user_id, user_id.clone())?))
            .and_where(col(self.kind).is_in(kinds));
        db.execute(&stmt).await?;
        Ok(())
    }

    pub(super) async fn list_user(&self, db: &Db, user_id: &Value) -> Result<Vec<Entry>, Halt> {
        let mut query = SelectQuery::new(self.table);
        query.where_eq(self.user_id, user_id.clone())?;
        db.all(&query)
            .await?
            .iter()
            .map(|row| self.entry(row))
            .collect()
    }

    /// Removes the expired entries of a user (each sign-in does it, so the table stays small).
    pub(crate) async fn prune_user(&self, db: &Db, user_id: &Value) -> Result<(), Halt> {
        let mut stmt = Query::delete();
        stmt.from_table(self.table.name)
            .and_where(col(self.user_id).eq(typed(self.user_id, user_id.clone())?))
            .and_where(col(self.expires_at).lt(typed(self.expires_at, format_timestamp(&crate::value::now()))?));
        db.execute(&stmt).await?;
        Ok(())
    }
}
