//! Optimistic locking with HTTP preconditions (`Resource::version`).
//!
//! - The ETag of a row is `"<hex>"`: a keyed BLAKE3 hash of the table, the primary key and the
//!   version column's value, keyed with `Api::etag_secret`. The raw version value never leaves
//!   the server, and clients cannot make a tag for a version they have not seen.
//! - `If-Match` on update, patch, delete and force_delete: the found row's tag must be in the
//!   list (strong comparison: weak `W/".."` tags never match), or `*` (any existing row).
//!   Otherwise `412 precondition.failed`. The write itself then says
//!   `WHERE pk = id AND version = <found value>`, so a change between the lookup and the write
//!   is a `412` too, never a lost update.
//! - `If-None-Match` on `GET`: a match (weak comparison, or `*`) turns a `200` into a `304`.

use axum::http::StatusCode;
use serde_json::Value;

use crate::error::{ApiError, Halt};
use crate::http::Request;
use crate::record::Record;
use crate::schema::{Column, ColumnType, Table};
use crate::value::{SqlValue, to_typed};

/// The `.version(..)` of a resource, as its endpoints see it.
#[derive(Clone, Copy)]
pub struct Version {
    /// The version column: a timestamp written by `touch`/`timestamps`, or an integer Kervan
    /// adds 1 to on every update and patch.
    pub column: Column,
    /// `.require_if_match()`: a write without `If-Match` is a `428`.
    pub require_if_match: bool,
    /// The key of `Api::etag_secret`; set by `Api::build()`.
    pub(crate) key: [u8; 32],
}

impl std::fmt::Debug for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key is a secret: never printed.
        f.debug_struct("Version")
            .field("column", &self.column.qualified())
            .field("require_if_match", &self.require_if_match)
            .finish_non_exhaustive()
    }
}

/// The key of `Api::etag_secret(..)`.
pub(crate) fn derive_key(secret: &str) -> [u8; 32] {
    blake3::derive_key("kervan 2026-12-14 etag", secret.as_bytes())
}

impl Version {
    /// Whether Kervan adds 1 to the column on every write (integer columns).
    pub(crate) fn counts(&self) -> bool {
        matches!(self.column.ty, ColumnType::Integer | ColumnType::BigInt)
    }

    /// The ETag of a stored row, `None` when the row has no version value (a null, or a hook
    /// that removed the column).
    pub(crate) fn etag(&self, table: &Table, row: &Record) -> Option<String> {
        let version = row.get(self.column).filter(|v| !v.is_null())?;
        let pk = row.get(table.primary_key)?;
        Some(tag(&self.key, table.name, pk, version))
    }

    /// Step `precondition.check`: the `If-Match` header against the found row. `Ok(Some(value))`
    /// is the version value the write must still find (`WHERE version = value`); `Ok(None)` means
    /// the write is not conditional (no header, or `*`).
    pub(crate) fn check_if_match(&self, req: &Request, table: &Table, row: &Record) -> Result<Option<SqlValue>, Halt> {
        let values = req.header_values("if-match");
        if values.is_empty() {
            if self.require_if_match {
                return Err(required().into());
            }
            return Ok(None);
        }
        let tags = parse_list(&values);
        if tags.contains(&"*") {
            // The row was found: it exists.
            return Ok(None);
        }
        let current = self.etag(table, row);
        let matches = current
            .as_deref()
            .is_some_and(|current| tags.contains(&current));
        if !matches {
            return Err(failed().into());
        }
        let value = row.get(self.column).cloned().unwrap_or_default();
        let typed = to_typed(self.column, &value)
            .map_err(|e| Halt::internal(format!("version of loaded row is invalid: {}", e.message())))?;
        Ok(Some(typed))
    }

    /// The `--explain` detail of `precondition.check`.
    pub(crate) fn describe(&self) -> String {
        let missing = if self.require_if_match { "no If-Match → 428" } else { "no If-Match → unconditional" };
        format!("If-Match vs ETag({}) → 412 · {missing}", self.column.name)
    }
}

/// The condition a write carries: `WHERE version = expected`, and whether it adds 1.
#[derive(Clone, Default)]
pub(crate) struct WriteGuard {
    pub column: Option<Column>,
    /// From `If-Match`: the version value the write must still find.
    pub expected: Option<SqlValue>,
    /// Integer version: `SET version = version + 1`.
    pub bump: bool,
}

impl WriteGuard {
    pub(crate) fn new(version: Option<&Version>, expected: Option<SqlValue>, bump: bool) -> Self {
        match version {
            Some(v) => Self { column: Some(v.column), expected, bump: bump && v.counts() },
            None => Self::default(),
        }
    }

    /// The `WHERE version = value` part, if the write is conditional.
    pub(crate) fn condition(&self) -> Option<(Column, &SqlValue)> {
        Some((self.column?, self.expected.as_ref()?))
    }

    /// The column to add 1 to, if any.
    pub(crate) fn bumped(&self) -> Option<Column> {
        self.column.filter(|_| self.bump)
    }
}

fn tag(key: &[u8; 32], table: &str, pk: &Value, version: &Value) -> String {
    let mut hasher = blake3::Hasher::new_keyed(key);
    // Each part is JSON or a plain name, separated by a byte none of them can hold unescaped.
    hasher.update(table.as_bytes());
    hasher.update(b"\n");
    hasher.update(pk.to_string().as_bytes());
    hasher.update(b"\n");
    hasher.update(version.to_string().as_bytes());
    let hash = hasher.finalize();
    let hex = hash.to_hex();
    format!("\"{}\"", &hex[..32])
}

/// The entity tags of `If-Match` / `If-None-Match` (all header lines, comma separated), as
/// written (`"abc"`, `W/"abc"` or `*`). Tags hold no comma (RFC 9110 §8.8.3).
fn parse_list<'a>(values: &[&'a str]) -> Vec<&'a str> {
    values
        .iter()
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect()
}

/// `If-None-Match` against the ETag of a response: weak comparison (`W/` is ignored on both).
pub(crate) fn none_match(values: &[&str], etag: &str) -> bool {
    let opaque = |t: &str| t.strip_prefix("W/").unwrap_or(t).to_string();
    let etag = opaque(etag);
    parse_list(values)
        .into_iter()
        .any(|t| t == "*" || opaque(t) == etag)
}

/// `412 precondition.failed`
pub(crate) fn failed() -> ApiError {
    ApiError::new(
        StatusCode::PRECONDITION_FAILED,
        "precondition.failed",
        "The item was changed after you read it. Read it again and retry.",
    )
}

/// `428 precondition.required`
pub(crate) fn required() -> ApiError {
    ApiError::new(
        StatusCode::PRECONDITION_REQUIRED,
        "precondition.required",
        "This request needs an If-Match header with the item's ETag.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_quoted_hex_and_depend_on_every_part() {
        let key = derive_key("0123456789abcdef0123456789abcdef");
        let a = tag(&key, "posts", &Value::from(1), &Value::from(3));
        assert_eq!(a.len(), 34);
        assert!(a.starts_with('"') && a.ends_with('"'));
        assert_ne!(a, tag(&key, "posts", &Value::from(1), &Value::from(4)));
        assert_ne!(a, tag(&key, "posts", &Value::from(2), &Value::from(3)));
        assert_ne!(a, tag(&key, "users", &Value::from(1), &Value::from(3)));
        assert_ne!(
            a,
            tag(&derive_key("another secret, also 32 bytes long"), "posts", &Value::from(1), &Value::from(3))
        );
    }

    #[test]
    fn lists_split_on_commas_and_lines() {
        assert_eq!(parse_list(&["\"a\", \"b\"", "W/\"c\""]), vec!["\"a\"", "\"b\"", "W/\"c\""]);
    }

    #[test]
    fn none_match_is_weak() {
        assert!(none_match(&["W/\"a\""], "\"a\""));
        assert!(none_match(&["\"x\", \"a\""], "\"a\""));
        assert!(none_match(&["*"], "\"a\""));
        assert!(!none_match(&["\"b\""], "\"a\""));
    }
}
