//! sea-query values → sqlx parameters. (sea-query-binder lags behind sqlx 0.9, so Kervan has its
//! own.) An unsupported value is an error, never a panic.

use sea_query::{Value as V, Values};
use sqlx::postgres::PgArguments;
use sqlx::sqlite::SqliteArguments;
use sqlx::{Postgres, Sqlite};

use crate::error::Halt;
use crate::value::{format_date, format_time, format_timestamp};

type SqliteQuery<'q> = sqlx::query::Query<'q, Sqlite, SqliteArguments>;
type PgQuery<'q> = sqlx::query::Query<'q, Postgres, PgArguments>;

pub(crate) fn bind_sqlite(mut q: SqliteQuery<'_>, values: Values) -> Result<SqliteQuery<'_>, Halt> {
    for value in values.0 {
        q = match value {
            V::Bool(v) => q.bind(v),
            V::Int(v) => q.bind(v.map(i64::from)),
            V::BigInt(v) => q.bind(v),
            V::BigUnsigned(v) => q.bind(v.map(to_i64).transpose()?),
            V::Double(v) => q.bind(v),
            V::String(v) => q.bind(v),
            V::Bytes(v) => q.bind(v),
            // SQLite has no native type for these: canonical text.
            V::ChronoDateTimeUtc(v) => q.bind(v.map(|at| format_timestamp(&at))),
            V::ChronoDate(v) => q.bind(v.map(|d| format_date(&d))),
            V::ChronoTime(v) => q.bind(v.map(|t| format_time(&t))),
            V::Uuid(v) => q.bind(v.map(|u| u.to_string())),
            V::Decimal(v) => q.bind(v.map(|d| d.to_string())),
            V::Json(v) => q.bind(v.map(|j| j.to_string())),
            V::Enum(v) => q.bind(enum_text(v)),
            other => return Err(unsupported(&other)),
        };
    }
    Ok(q)
}

pub(crate) fn bind_pg(mut q: PgQuery<'_>, values: Values) -> Result<PgQuery<'_>, Halt> {
    for value in values.0 {
        q = match value {
            V::Bool(v) => q.bind(v),
            V::Int(v) => q.bind(v),
            V::BigInt(v) => q.bind(v),
            V::BigUnsigned(v) => q.bind(v.map(to_i64).transpose()?),
            V::Double(v) => q.bind(v),
            V::String(v) => q.bind(v),
            V::Bytes(v) => q.bind(v),
            V::ChronoDateTimeUtc(v) => q.bind(v),
            V::ChronoDate(v) => q.bind(v),
            V::ChronoTime(v) => q.bind(v),
            V::Uuid(v) => q.bind(v),
            V::Decimal(v) => q.bind(v),
            V::Json(v) => q.bind(v.map(|j| *j)),
            V::Enum(v) => q.bind(enum_text(v)),
            other => return Err(unsupported(&other)),
        };
    }
    Ok(q)
}

/// MySQL: timestamps as UTC `DATETIME` (the session time zone is `+00:00`), UUIDs as text (MySQL
/// has no UUID type; MariaDB's casts from text), JSON as text (both servers parse it).
#[cfg(feature = "mysql")]
pub(crate) fn bind_mysql(mut q: MySqlQuery<'_>, values: Values) -> Result<MySqlQuery<'_>, Halt> {
    for value in values.0 {
        q = match value {
            V::Bool(v) => q.bind(v),
            V::Int(v) => q.bind(v),
            V::BigInt(v) => q.bind(v),
            V::BigUnsigned(v) => q.bind(v.map(to_i64).transpose()?),
            V::Double(v) => q.bind(v),
            V::String(v) => q.bind(v),
            V::Bytes(v) => q.bind(v),
            V::ChronoDateTimeUtc(v) => q.bind(v),
            V::ChronoDate(v) => q.bind(v),
            V::ChronoTime(v) => q.bind(v),
            V::Uuid(v) => q.bind(v.map(|u| u.to_string())),
            V::Decimal(v) => q.bind(v),
            V::Json(v) => q.bind(v.map(|j| j.to_string())),
            V::Enum(v) => q.bind(enum_text(v)),
            other => return Err(unsupported(&other)),
        };
    }
    Ok(q)
}

/// An enum value as text. PostgreSQL's query builder already turned it into text with a
/// `::type` cast; MySQL and SQLite get the text itself.
fn enum_text(value: sea_query::OptionEnum) -> Option<String> {
    match value {
        sea_query::OptionEnum::Some(e) => Some(e.value.into_owned()),
        sea_query::OptionEnum::None(_) => None,
    }
}

#[cfg(feature = "mysql")]
type MySqlQuery<'q> = sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments>;

/// `LIMIT`/`OFFSET` arrive as unsigned. Checked, never truncated.
fn to_i64(v: u64) -> Result<i64, Halt> {
    i64::try_from(v).map_err(|_| Halt::internal(format!("value {v} does not fit into a 64-bit signed integer")))
}

fn unsupported(value: &V) -> Halt {
    Halt::internal(format!("value type not supported by this backend: {value:?}"))
}

/// A raw query's parameter, from JSON. Objects and arrays are refused: write them with a
/// `$1::jsonb` cast from text if you mean JSON.
#[derive(Clone)]
pub(crate) enum RawParam {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

impl RawParam {
    pub(crate) fn from_json(index: usize, value: &serde_json::Value) -> Result<Self, Halt> {
        use serde_json::Value as J;
        Ok(match value {
            J::Null => RawParam::Null,
            J::Bool(b) => RawParam::Bool(*b),
            J::Number(n) => match (n.as_i64(), n.as_f64()) {
                (Some(i), _) => RawParam::Int(i),
                (None, Some(f)) => RawParam::Float(f),
                _ => {
                    return Err(Halt::internal(format!(
                        "raw SQL parameter ${}: {n} does not fit i64 or f64",
                        index + 1
                    )));
                }
            },
            J::String(s) => RawParam::Text(s.clone()),
            J::Array(_) | J::Object(_) => {
                return Err(Halt::internal(format!(
                    "raw SQL parameter ${}: arrays and objects are not bound; pass `value.to_string()` and cast it in SQL (`$1::jsonb`)",
                    index + 1
                )));
            }
        })
    }
}

pub(crate) fn bind_raw_sqlite(mut q: SqliteQuery<'_>, params: Vec<RawParam>) -> SqliteQuery<'_> {
    for param in params {
        q = match param {
            RawParam::Null => q.bind(None::<String>),
            RawParam::Bool(v) => q.bind(v),
            RawParam::Int(v) => q.bind(v),
            RawParam::Float(v) => q.bind(v),
            RawParam::Text(v) => q.bind(v),
        };
    }
    q
}

pub(crate) fn bind_raw_pg(mut q: PgQuery<'_>, params: Vec<RawParam>) -> PgQuery<'_> {
    for param in params {
        q = match param {
            RawParam::Null => q.bind(UntypedNull),
            RawParam::Bool(v) => q.bind(v),
            RawParam::Int(v) => q.bind(v),
            RawParam::Float(v) => q.bind(v),
            RawParam::Text(v) => q.bind(v),
        };
    }
    q
}

/// A Postgres `NULL` whose type the server infers from where it is used (parameter type oid 0).
/// A typed `NULL` (`None::<String>`) would be `text`, and `INSERT .. (age) VALUES ($1)` refuses
/// text for an integer column. No bytes are sent, so the parameter format does not matter.
struct UntypedNull;

impl sqlx::Type<Postgres> for UntypedNull {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        sqlx::postgres::PgTypeInfo::with_oid(sqlx::postgres::types::Oid(0))
    }
}

impl sqlx::Encode<'_, Postgres> for UntypedNull {
    fn encode_by_ref(
        &self,
        _buf: &mut sqlx::postgres::PgArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        Ok(sqlx::encode::IsNull::Yes)
    }
}

/// MySQL needs no untyped `NULL`: it converts a typed one on assignment.
#[cfg(feature = "mysql")]
pub(crate) fn bind_raw_mysql(mut q: MySqlQuery<'_>, params: Vec<RawParam>) -> MySqlQuery<'_> {
    for param in params {
        q = match param {
            RawParam::Null => q.bind(None::<String>),
            RawParam::Bool(v) => q.bind(v),
            RawParam::Int(v) => q.bind(v),
            RawParam::Float(v) => q.bind(v),
            RawParam::Text(v) => q.bind(v),
        };
    }
    q
}
