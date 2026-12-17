//! `AuthUsers`: the table people sign in with, and which of its columns mean what. Nothing is
//! guessed from names: every column is written out.

use serde_json::Value;

use crate::db::Db;
use crate::error::Halt;
use crate::query::SelectQuery;
use crate::record::Record;
use crate::schema::{Column, Table};

/// The users table of an auth.
///
/// ```ignore
/// pub const USERS: AuthUsers = AuthUsers {
///     table: &users::TABLE,
///     login: users::EMAIL,                         // what people type to sign in
///     password: users::PASSWORD_HASH,              // argon2id PHC string, written by Kervan
///     verified_at: Some(users::EMAIL_VERIFIED_AT), // or None: no email verification
/// };
/// ```
///
/// `login` should have a unique index. `password` is never sent in a response of the auth's
/// routes. `Api::build()` checks the columns (`KERVAN-E074`).
#[derive(Clone, Copy, Debug)]
pub struct AuthUsers {
    pub table: &'static Table,
    pub login: Column,
    pub password: Column,
    /// A nullable `Timestamp`: when the address was verified. Needed by `verify_email()` and
    /// `.require_verified()`.
    pub verified_at: Option<Column>,
}

impl AuthUsers {
    /// The user with this login, if any. The value is compared as the database compares it
    /// (MySQL collations are usually case-insensitive; elsewhere normalize it in a hook).
    pub(crate) async fn by_login(&self, db: &Db, login: &str) -> Result<Option<Record>, Halt> {
        let mut query = SelectQuery::new(self.table);
        query.where_eq(self.login, login)?;
        db.first(&query).await
    }

    pub(crate) async fn by_id(&self, db: &Db, id: &Value) -> Result<Option<Record>, Halt> {
        let mut query = SelectQuery::new(self.table);
        query.where_eq(self.table.primary_key, id.clone())?;
        db.first(&query).await
    }

    /// The row's primary key.
    pub(crate) fn id_of(&self, user: &Record) -> Result<Value, Halt> {
        user.get(self.table.primary_key)
            .filter(|v| !v.is_null())
            .cloned()
            .ok_or_else(|| Halt::internal(format!("a {} row has no {}", self.table.name, self.table.primary_key.name)))
    }

    /// The row as a response may show it: never the password hash.
    pub(crate) fn public(&self, mut user: Record) -> Record {
        user.remove(self.password);
        user
    }
}
