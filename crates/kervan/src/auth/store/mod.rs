//! Where a guard keeps what it issued: sessions, opaque access tokens, refresh tokens, API keys,
//! password reset and email verification tokens. Only digests are stored (`token::digest`).
//!
//! | Store | Survives a restart | Shared by processes | Use |
//! |---|---|---|---|
//! | `Store::table(SESSIONS)` | yes | yes | most apps: a table you create |
//! | `Store::redis(redis)` | yes (Redis persistence) | yes | many processes, no table |
//! | `Store::memory()` | no | no | tests, one process |

mod memory;
#[cfg(feature = "redis")]
mod redis;
mod table;

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use serde_json::Value;

pub use table::SessionTable;

use crate::db::Db;
use crate::error::Halt;

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A cookie session.
    Session,
    /// An opaque bearer access token.
    Access,
    Refresh,
    /// A password reset token (one use).
    Reset,
    /// An email verification token (one use).
    Verify,
    ApiKey,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Session => "session",
            Kind::Access => "access",
            Kind::Refresh => "refresh",
            Kind::Reset => "reset",
            Kind::Verify => "verify",
            Kind::ApiKey => "api_key",
        }
    }

    pub fn parse(text: &str) -> Option<Kind> {
        [Kind::Session, Kind::Access, Kind::Refresh, Kind::Reset, Kind::Verify, Kind::ApiKey]
            .into_iter()
            .find(|k| k.as_str() == text)
    }
}

/// One stored entry. `hash` is the token's digest; `family` groups what one sign-in issued
/// (a session, or an access token and its chain of refresh tokens), so signing out ends them
/// together.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub kind: Kind,
    pub hash: String,
    pub user_id: Value,
    pub family: String,
    pub label: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub used_at: Option<DateTime<Utc>>,
}

impl Entry {
    pub fn new(kind: Kind, hash: String, user_id: Value, family: String, ttl: Option<std::time::Duration>) -> Self {
        let created_at = crate::value::now();
        let expires_at = ttl.and_then(|ttl| chrono::Duration::from_std(ttl).ok().map(|d| created_at + d));
        Self { kind, hash, user_id, family, label: None, created_at, expires_at, used_at: None }
    }

    pub fn expired(&self) -> bool {
        self.expires_at.is_some_and(|at| at <= crate::value::now())
    }

    /// Seconds left (for Redis expiry); `None` when it never expires.
    #[cfg(feature = "redis")]
    pub fn seconds_left(&self) -> Option<u64> {
        self.expires_at.map(|at| {
            (at - crate::value::now())
                .num_seconds()
                .max(1)
                .unsigned_abs()
        })
    }
}

/// Where a guard keeps its entries. Cloning shares it.
#[derive(Clone)]
pub struct Store(pub(crate) Backend);

#[derive(Clone)]
pub(crate) enum Backend {
    Table(Box<SessionTable>),
    Memory(Arc<Mutex<memory::Entries>>),
    #[cfg(feature = "redis")]
    Redis(crate::redis::RedisStore),
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

impl Store {
    /// A table you create (its SQL is in the guide for agents, llm/auth.md), named column by column.
    /// Writes run in the request's transaction.
    pub fn table(sessions: SessionTable) -> Self {
        Store(Backend::Table(Box::new(sessions)))
    }

    /// In this process only: empty at every start, not shared. For tests and trying things out.
    pub fn memory() -> Self {
        Store(Backend::Memory(Arc::default()))
    }

    /// Redis (feature `redis`): entries expire with their token, every process sees them. Keys
    /// are `<namespace>-auth:..` and hold digests, never tokens.
    #[cfg(feature = "redis")]
    pub fn redis(store: crate::redis::RedisStore) -> Self {
        Store(Backend::Redis(store))
    }

    pub(crate) fn describe(&self) -> String {
        match &self.0 {
            Backend::Table(t) => format!("table {}", t.table.name),
            Backend::Memory(_) => "memory".into(),
            #[cfg(feature = "redis")]
            Backend::Redis(r) => format!("redis {}", r.namespace_name()),
        }
    }

    pub(crate) fn session_table(&self) -> Option<&SessionTable> {
        match &self.0 {
            Backend::Table(t) => Some(t),
            _ => None,
        }
    }

    pub(crate) async fn insert(&self, db: &Db, entry: &Entry) -> Result<(), Halt> {
        match &self.0 {
            Backend::Table(t) => t.insert(db, entry).await,
            Backend::Memory(m) => memory::lock(m)?.insert(entry.clone()),
            #[cfg(feature = "redis")]
            Backend::Redis(r) => redis::insert(r, entry).await,
        }
    }

    /// The entry of `hash` if it is of `kind` and not expired.
    pub(crate) async fn find(&self, db: &Db, kind: Kind, hash: &str) -> Result<Option<Entry>, Halt> {
        let found = match &self.0 {
            Backend::Table(t) => t.find(db, kind, hash).await?,
            Backend::Memory(m) => memory::lock(m)?.find(kind, hash),
            #[cfg(feature = "redis")]
            Backend::Redis(r) => redis::find(r, kind, hash).await?,
        };
        Ok(found.filter(|e| !e.expired()))
    }

    /// Marks the entry used. `true` for the one caller that did it first; `false` when it was
    /// already used (or is gone). This is what makes a refresh or reset token single-use under
    /// concurrent requests.
    pub(crate) async fn consume(&self, db: &Db, kind: Kind, hash: &str) -> Result<bool, Halt> {
        match &self.0 {
            Backend::Table(t) => t.consume(db, kind, hash).await,
            Backend::Memory(m) => Ok(memory::lock(m)?.consume(kind, hash)),
            #[cfg(feature = "redis")]
            Backend::Redis(r) => redis::consume(r, kind, hash).await,
        }
    }

    /// Removes every entry of a family (a sign-in, or one API key).
    pub(crate) async fn delete_family(&self, db: &Db, family: &str) -> Result<(), Halt> {
        match &self.0 {
            Backend::Table(t) => t.delete_family(db, family).await,
            Backend::Memory(m) => {
                memory::lock(m)?.delete(|e| e.family == family);
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(r) => redis::delete_family(r, family).await,
        }
    }

    /// Removes every entry of `user_id` of these kinds (sign out everywhere, a new password).
    pub(crate) async fn delete_user(&self, db: &Db, user_id: &Value, kinds: &[Kind]) -> Result<(), Halt> {
        match &self.0 {
            Backend::Table(t) => t.delete_user(db, user_id, kinds).await,
            Backend::Memory(m) => {
                memory::lock(m)?.delete(|e| same_id(&e.user_id, user_id) && kinds.contains(&e.kind));
                Ok(())
            }
            #[cfg(feature = "redis")]
            Backend::Redis(r) => redis::delete_user(r, user_id, kinds).await,
        }
    }

    /// The live entries of `user_id` of these kinds, oldest first.
    pub(crate) async fn list_user(&self, db: &Db, user_id: &Value, kinds: &[Kind]) -> Result<Vec<Entry>, Halt> {
        let mut entries = match &self.0 {
            Backend::Table(t) => t.list_user(db, user_id).await?,
            Backend::Memory(m) => memory::lock(m)?.list(|e| same_id(&e.user_id, user_id)),
            #[cfg(feature = "redis")]
            Backend::Redis(r) => redis::list_user(r, user_id).await?,
        };
        entries.retain(|e| kinds.contains(&e.kind) && !e.expired() && e.used_at.is_none());
        entries.sort_by_key(|e| e.created_at);
        Ok(entries)
    }
}

/// `7` and `"7"` are the same user (a JWT `sub` is always text).
pub(crate) fn same_id(a: &Value, b: &Value) -> bool {
    a == b || id_text(a) == id_text(b)
}

pub(crate) fn id_text(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
