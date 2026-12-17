//! Rows → `Record`, using the generated column types. Decoding is strict: a value that does not
//! match the schema is an error ("schema drift"), never a silently wrong JSON value.

use serde_json::{Map, Number, Value as Json};
use sqlx::postgres::PgRow;
use sqlx::sqlite::SqliteRow;
use sqlx::{Column as _, Row, TypeInfo, ValueRef};

use crate::error::Halt;
use crate::record::Record;
use crate::schema::{Column, ColumnType, Table};
use crate::value::{format_date, format_time, format_timestamp, parse_date, parse_time, parse_timestamp};

pub(crate) fn sqlite_row(row: &SqliteRow, shape: Shape<'_>) -> Result<Record, Halt> {
    let mut map = Map::new();
    for (i, meta) in row.columns().iter().enumerate() {
        let (key, column) = known(shape, meta.name())?;
        let raw = row.try_get_raw(i)?;
        let value = if raw.is_null() {
            Json::Null
        } else {
            let storage = raw.type_info().name().to_string();
            sqlite_value(row, i, column, &storage)?
        };
        map.insert(key, value);
    }
    Ok(Record::from_map(map))
}

fn sqlite_value(row: &SqliteRow, i: usize, column: Column, storage: &str) -> Result<Json, Halt> {
    let text = || row.try_get::<String, _>(i);
    Ok(match (column.ty, storage) {
        (ColumnType::Integer | ColumnType::BigInt, "INTEGER") => Json::from(row.try_get::<i64, _>(i)?),
        (ColumnType::Boolean, "INTEGER") => match row.try_get::<i64, _>(i)? {
            0 => Json::Bool(false),
            1 => Json::Bool(true),
            other => return Err(drift_value(column, &other.to_string())),
        },
        (ColumnType::Real, "REAL" | "INTEGER") => float(column, row.try_get::<f64, _>(i)?)?,
        (ColumnType::Text | ColumnType::Varchar(_) | ColumnType::Uuid | ColumnType::Numeric, "TEXT") => {
            Json::from(text()?)
        }
        (ColumnType::Timestamp, "TEXT") => {
            let raw = text()?;
            let at = parse_timestamp(&raw).ok_or_else(|| drift_value(column, &raw))?;
            Json::from(format_timestamp(&at))
        }
        (ColumnType::Date, "TEXT") => {
            let raw = text()?;
            let day = parse_date(&raw).ok_or_else(|| drift_value(column, &raw))?;
            Json::from(format_date(&day))
        }
        (ColumnType::Time, "TEXT") => {
            let raw = text()?;
            let at = parse_time(&raw).ok_or_else(|| drift_value(column, &raw))?;
            Json::from(format_time(&at))
        }
        (ColumnType::Json, "TEXT") => {
            serde_json::from_str(&text()?).map_err(|e| drift_value(column, &e.to_string()))?
        }
        // A JSON-typed column with NUMERIC affinity stores `5` as an integer; same value.
        (ColumnType::Json, "INTEGER") => Json::from(row.try_get::<i64, _>(i)?),
        (ColumnType::Json, "REAL") => float(column, row.try_get::<f64, _>(i)?)?,
        (ColumnType::Blob, "BLOB") => Json::from(row.try_get::<Vec<u8>, _>(i)?),
        (ColumnType::Enum(e), "TEXT") => enum_label(column, e.values, row.try_get::<String, _>(i)?)?,
        (_, storage) => return Err(drift(column, storage)),
    })
}

pub(crate) fn pg_row(row: &PgRow, shape: Shape<'_>) -> Result<Record, Halt> {
    let mut map = Map::new();
    for (i, meta) in row.columns().iter().enumerate() {
        let (key, column) = known(shape, meta.name())?;
        let raw = row.try_get_raw(i)?;
        let value = if raw.is_null() {
            Json::Null
        } else {
            let pg_type = raw.type_info().name().to_string();
            pg_value(row, i, column, &pg_type)?
        };
        map.insert(key, value);
    }
    Ok(Record::from_map(map))
}

fn pg_value(row: &PgRow, i: usize, column: Column, pg_type: &str) -> Result<Json, Halt> {
    Ok(match (column.ty, pg_type) {
        (ColumnType::Integer, "INT2") => Json::from(row.try_get::<i16, _>(i)?),
        (ColumnType::Integer, "INT4") => Json::from(row.try_get::<i32, _>(i)?),
        (ColumnType::BigInt, "INT8") => Json::from(row.try_get::<i64, _>(i)?),
        (ColumnType::Real, "FLOAT4") => float(column, f64::from(row.try_get::<f32, _>(i)?))?,
        (ColumnType::Real, "FLOAT8") => float(column, row.try_get::<f64, _>(i)?)?,
        (ColumnType::Boolean, "BOOL") => Json::from(row.try_get::<bool, _>(i)?),
        (ColumnType::Text, "TEXT") | (ColumnType::Varchar(_), "VARCHAR" | "BPCHAR") => {
            Json::from(row.try_get::<String, _>(i)?)
        }
        (ColumnType::Timestamp, "TIMESTAMPTZ") => {
            Json::from(format_timestamp(&row.try_get::<chrono::DateTime<chrono::Utc>, _>(i)?))
        }
        (ColumnType::Date, "DATE") => date(column, row.try_get::<chrono::NaiveDate, _>(i)?)?,
        (ColumnType::Time, "TIME") => Json::from(format_time(&row.try_get::<chrono::NaiveTime, _>(i)?)),
        (ColumnType::Uuid, "UUID") => Json::from(row.try_get::<uuid::Uuid, _>(i)?.to_string()),
        (ColumnType::Numeric, "NUMERIC") => Json::from(row.try_get::<rust_decimal::Decimal, _>(i)?.to_string()),
        (ColumnType::Json, "JSON" | "JSONB") => row.try_get::<Json, _>(i)?,
        (ColumnType::Blob, "BYTEA") => Json::from(row.try_get::<Vec<u8>, _>(i)?),
        // An enum type has its own oid, which no Rust type claims: the bytes are its label text.
        (ColumnType::Enum(e), t) if t == e.type_name => {
            enum_label(column, e.values, row.try_get_unchecked::<String, _>(i)?)?
        }
        (_, other) => return Err(drift(column, other)),
    })
}

/// A stored enum value that the generated list does not have means the type changed since
/// `schema pull`: drift, not a value to pass on.
fn enum_label(column: Column, values: &[&str], label: String) -> Result<Json, Halt> {
    if !values.contains(&label.as_str()) {
        return Err(drift_value(column, &format!("enum value {label:?} is not in the schema")));
    }
    Ok(Json::from(label))
}

#[cfg(feature = "mysql")]
pub(crate) fn mysql_row(row: &sqlx::mysql::MySqlRow, shape: Shape<'_>) -> Result<Record, Halt> {
    let mut map = Map::new();
    for (i, meta) in row.columns().iter().enumerate() {
        let (key, column) = known(shape, meta.name())?;
        let raw = row.try_get_raw(i)?;
        let value = if raw.is_null() {
            Json::Null
        } else {
            let my_type = raw.type_info().name().to_string();
            mysql_value(row, i, column, &my_type)?
        };
        map.insert(key, value);
    }
    Ok(Record::from_map(map))
}

/// Integer types as MySQL reports them (`TINYINT(1)` is `BOOLEAN`).
#[cfg(feature = "mysql")]
const MYSQL_INTS: [&str; 6] = ["TINYINT", "SMALLINT", "MEDIUMINT", "INT", "BIGINT", "INT UNSIGNED"];

#[cfg(feature = "mysql")]
fn mysql_value(row: &sqlx::mysql::MySqlRow, i: usize, column: Column, my_type: &str) -> Result<Json, Halt> {
    let text = || -> Result<String, Halt> {
        // A text column with a binary collation arrives as bytes.
        match row.try_get::<String, _>(i) {
            Ok(text) => Ok(text),
            Err(_) => {
                String::from_utf8(row.try_get::<Vec<u8>, _>(i)?).map_err(|_| drift_value(column, "non-UTF-8 bytes"))
            }
        }
    };
    Ok(match (column.ty, my_type) {
        (ColumnType::Integer | ColumnType::BigInt, t) if MYSQL_INTS.contains(&t) => {
            Json::from(row.try_get::<i64, _>(i)?)
        }
        (ColumnType::Integer | ColumnType::BigInt, "SMALLINT UNSIGNED" | "TINYINT UNSIGNED" | "MEDIUMINT UNSIGNED") => {
            Json::from(row.try_get::<u32, _>(i)?)
        }
        (ColumnType::Boolean, "BOOLEAN" | "TINYINT") => match row.try_get::<i8, _>(i)? {
            0 => Json::Bool(false),
            1 => Json::Bool(true),
            other => return Err(drift_value(column, &other.to_string())),
        },
        (ColumnType::Real, "FLOAT") => float(column, f64::from(row.try_get::<f32, _>(i)?))?,
        (ColumnType::Real, "DOUBLE") => float(column, row.try_get::<f64, _>(i)?)?,
        (ColumnType::Numeric, "DECIMAL") => Json::from(row.try_get::<rust_decimal::Decimal, _>(i)?.to_string()),
        (
            ColumnType::Text | ColumnType::Varchar(_) | ColumnType::Uuid,
            "VARCHAR" | "CHAR" | "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM" | "VARBINARY" | "BINARY"
            | "BLOB",
        ) => Json::from(text()?),
        (ColumnType::Timestamp, "DATETIME" | "TIMESTAMP") => {
            Json::from(format_timestamp(&row.try_get::<chrono::DateTime<chrono::Utc>, _>(i)?))
        }
        (ColumnType::Date, "DATE") => date(column, row.try_get::<chrono::NaiveDate, _>(i)?)?,
        // MySQL's TIME is a duration (-838:59:59 to 838:59:59); a value outside one day does not
        // decode as a time of day and is an error, never shown as another time.
        (ColumnType::Time, "TIME") => Json::from(format_time(&row.try_get::<chrono::NaiveTime, _>(i)?)),
        (ColumnType::Json, "JSON") => row.try_get::<Json, _>(i)?,
        // MariaDB: JSON is LONGTEXT with a json_valid CHECK.
        (ColumnType::Json, "TEXT" | "LONGTEXT" | "BLOB") => {
            serde_json::from_str(&text()?).map_err(|e| drift_value(column, &e.to_string()))?
        }
        (ColumnType::Blob, "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" | "VARBINARY" | "BINARY") => {
            Json::from(row.try_get::<Vec<u8>, _>(i)?)
        }
        (ColumnType::Enum(e), "ENUM" | "VARCHAR" | "CHAR" | "STRING") => enum_label(column, e.values, text()?)?,
        (_, other) => return Err(drift(column, other)),
    })
}

#[cfg(feature = "mysql")]
pub(crate) fn mysql_raw_row(row: &sqlx::mysql::MySqlRow) -> Result<Record, Halt> {
    let mut map = Map::new();
    for (i, meta) in row.columns().iter().enumerate() {
        let raw = row.try_get_raw(i)?;
        let value = if raw.is_null() {
            Json::Null
        } else {
            let my_type = raw.type_info().name().to_string();
            match my_type.as_str() {
                // `TINYINT(1)` cannot be told apart from a small number here: it is a number.
                t if MYSQL_INTS.contains(&t) || t == "BOOLEAN" => Json::from(row.try_get::<i64, _>(i)?),
                "TINYINT UNSIGNED" | "SMALLINT UNSIGNED" | "MEDIUMINT UNSIGNED" => {
                    Json::from(row.try_get::<u32, _>(i)?)
                }
                "BIGINT UNSIGNED" => Json::from(row.try_get::<u64, _>(i)?),
                "FLOAT" => raw_float(meta.name(), f64::from(row.try_get::<f32, _>(i)?))?,
                "DOUBLE" => raw_float(meta.name(), row.try_get::<f64, _>(i)?)?,
                "DECIMAL" => Json::from(row.try_get::<rust_decimal::Decimal, _>(i)?.to_string()),
                "VARCHAR" | "CHAR" | "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM" => {
                    Json::from(row.try_get::<String, _>(i)?)
                }
                "DATETIME" | "TIMESTAMP" => {
                    Json::from(format_timestamp(&row.try_get::<chrono::DateTime<chrono::Utc>, _>(i)?))
                }
                "DATE" => Json::from(format_date(&row.try_get::<chrono::NaiveDate, _>(i)?)),
                "TIME" => Json::from(format_time(&row.try_get::<chrono::NaiveTime, _>(i)?)),
                "JSON" => row.try_get::<Json, _>(i)?,
                "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" | "VARBINARY" | "BINARY" => {
                    Json::from(row.try_get::<Vec<u8>, _>(i)?)
                }
                other => return Err(raw_type_mysql(meta.name(), other)),
            }
        };
        map.insert(meta.name().to_string(), value);
    }
    Ok(Record::from_map(map))
}

#[cfg(feature = "mysql")]
fn raw_type_mysql(name: &str, found: &str) -> Halt {
    Halt::internal(format!(
        "raw SQL column `{name}` has type {found}, which has no JSON form here. fix: cast it in the SQL, e.g. `CAST({name} AS CHAR)`"
    ))
}

/// How to read the columns of a result: the table's own, plus extra columns selected under an
/// alias (a pivot table's columns in a `through` query). Every one has its generated type.
#[derive(Clone, Copy)]
pub(crate) struct Shape<'a> {
    pub table: &'a Table,
    pub extra: &'a [(String, Column)],
}

impl<'a> From<&'a Table> for Shape<'a> {
    fn from(table: &'a Table) -> Self {
        Self { table, extra: &[] }
    }
}

/// The record key and the column type of a result column.
fn known(shape: Shape<'_>, name: &str) -> Result<(String, Column), Halt> {
    if let Some(column) = shape.table.find(name) {
        return Ok((column.name.to_string(), column));
    }
    if let Some((alias, column)) = shape.extra.iter().find(|(alias, _)| alias == name) {
        return Ok((alias.clone(), *column));
    }
    Err(Halt::internal(format!(
        "query returned column `{name}`, which is not in the generated schema of {}",
        shape.table.name
    )))
}

fn float(column: Column, f: f64) -> Result<Json, Halt> {
    Number::from_f64(f)
        .map(Json::Number)
        .ok_or_else(|| drift_value(column, &f.to_string()))
}

/// A stored day outside 1000–9999 (Postgres allows more) is drift: the API could not write it
/// back, so it is not shown as if it were valid.
fn date(column: Column, day: chrono::NaiveDate) -> Result<Json, Halt> {
    let text = format_date(&day);
    match parse_date(&text) {
        Some(_) => Ok(Json::from(text)),
        None => Err(drift_value(column, &day.to_string())),
    }
}

fn drift(column: Column, found: &str) -> Halt {
    Halt::internal(format!(
        "schema drift: {} is {:?} in the generated schema but {found} in the database. fix: run `kervan schema pull`",
        column.qualified(),
        column.ty
    ))
}

fn drift_value(column: Column, found: &str) -> Halt {
    Halt::internal(format!(
        "schema drift: {} holds `{found}`, which is not a valid {:?} value. fix: correct the data or run `kervan schema pull`",
        column.qualified(),
        column.ty
    ))
}

/// A raw query's row: every column by the type the database reports, since there is no
/// generated schema to check it against. A type without a JSON form here is an error that says
/// to cast it in SQL.
pub(crate) fn sqlite_raw_row(row: &SqliteRow) -> Result<Record, Halt> {
    let mut map = Map::new();
    for (i, meta) in row.columns().iter().enumerate() {
        let raw = row.try_get_raw(i)?;
        let value = if raw.is_null() {
            Json::Null
        } else {
            let storage = raw.type_info().name().to_string();
            match storage.as_str() {
                "INTEGER" => Json::from(row.try_get::<i64, _>(i)?),
                "REAL" => raw_float(meta.name(), row.try_get::<f64, _>(i)?)?,
                "TEXT" => Json::from(row.try_get::<String, _>(i)?),
                "BLOB" => Json::from(row.try_get::<Vec<u8>, _>(i)?),
                other => return Err(raw_type(meta.name(), other)),
            }
        };
        map.insert(meta.name().to_string(), value);
    }
    Ok(Record::from_map(map))
}

pub(crate) fn pg_raw_row(row: &PgRow) -> Result<Record, Halt> {
    let mut map = Map::new();
    for (i, meta) in row.columns().iter().enumerate() {
        let raw = row.try_get_raw(i)?;
        let value = if raw.is_null() {
            Json::Null
        } else {
            let pg_type = raw.type_info().name().to_string();
            match pg_type.as_str() {
                "INT2" => Json::from(row.try_get::<i16, _>(i)?),
                "INT4" => Json::from(row.try_get::<i32, _>(i)?),
                "INT8" => Json::from(row.try_get::<i64, _>(i)?),
                "FLOAT4" => raw_float(meta.name(), f64::from(row.try_get::<f32, _>(i)?))?,
                "FLOAT8" => raw_float(meta.name(), row.try_get::<f64, _>(i)?)?,
                "BOOL" => Json::from(row.try_get::<bool, _>(i)?),
                "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" => Json::from(row.try_get::<String, _>(i)?),
                "TIMESTAMPTZ" => Json::from(format_timestamp(&row.try_get::<chrono::DateTime<chrono::Utc>, _>(i)?)),
                "DATE" => Json::from(format_date(&row.try_get::<chrono::NaiveDate, _>(i)?)),
                "TIME" => Json::from(format_time(&row.try_get::<chrono::NaiveTime, _>(i)?)),
                "UUID" => Json::from(row.try_get::<uuid::Uuid, _>(i)?.to_string()),
                "NUMERIC" => Json::from(row.try_get::<rust_decimal::Decimal, _>(i)?.to_string()),
                "JSON" | "JSONB" => row.try_get::<Json, _>(i)?,
                "BYTEA" => Json::from(row.try_get::<Vec<u8>, _>(i)?),
                other => return Err(raw_type(meta.name(), other)),
            }
        };
        map.insert(meta.name().to_string(), value);
    }
    Ok(Record::from_map(map))
}

fn raw_float(name: &str, f: f64) -> Result<Json, Halt> {
    Number::from_f64(f)
        .map(Json::Number)
        .ok_or_else(|| Halt::internal(format!("raw SQL column `{name}` is {f}, which JSON cannot hold")))
}

fn raw_type(name: &str, found: &str) -> Halt {
    Halt::internal(format!(
        "raw SQL column `{name}` has type {found}, which has no JSON form here. fix: cast it in the SQL, e.g. `{name}::text`"
    ))
}
