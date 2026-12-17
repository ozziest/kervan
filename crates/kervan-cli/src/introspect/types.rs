use kervan::schema::{ColumnType, EnumType};

/// SQLite declared type → `ColumnType`. SQLite accepts any type name; Kervan accepts the common
/// ones and refuses the rest so nothing is silently misread.
pub fn sqlite_type(declared: &str) -> Result<ColumnType, String> {
    let upper = declared.trim().to_ascii_uppercase();
    let (base, args) = match upper.split_once('(') {
        Some((base, rest)) => (base.trim().to_string(), Some(rest.trim_end_matches(')').trim().to_string())),
        None => (upper.clone(), None),
    };
    Ok(match base.as_str() {
        "INTEGER" | "BIGINT" | "INT8" => ColumnType::BigInt,
        "INT" | "INT4" | "SMALLINT" | "INT2" | "TINYINT" | "MEDIUMINT" => ColumnType::Integer,
        "REAL" | "DOUBLE" | "DOUBLE PRECISION" | "FLOAT" => ColumnType::Real,
        "BOOLEAN" | "BOOL" => ColumnType::Boolean,
        "TEXT" | "CLOB" => ColumnType::Text,
        "VARCHAR" | "CHARACTER VARYING" | "NVARCHAR" | "VARYING CHARACTER" => {
            match args.as_deref().map(str::parse::<u32>) {
                Some(Ok(n)) => ColumnType::Varchar(n),
                Some(Err(_)) => return Err(format!("cannot read the length of `{declared}`")),
                None => ColumnType::Text,
            }
        }
        "TIMESTAMP" | "TIMESTAMPTZ" | "DATETIME" => ColumnType::Timestamp,
        // Stored as text (`2026-01-02`, `14:30:00.000000`): not well-formed numbers, so SQLite's
        // NUMERIC affinity keeps them as text.
        "DATE" => ColumnType::Date,
        "TIME" => ColumnType::Time,
        "UUID" => ColumnType::Uuid,
        "JSON" | "JSONB" => ColumnType::Json,
        "BLOB" => ColumnType::Blob,
        "NUMERIC" | "DECIMAL" => {
            return Err(format!(
                "`{declared}` is not supported on SQLite: its NUMERIC affinity silently turns '12.50' into 12.5. \
                 Declare it as TEXT (exact, read as text) or REAL (approximate)"
            ));
        }
        "" => return Err("has no declared type. Declare one (e.g. TEXT, INTEGER)".to_string()),
        _ => return Err(format!("unsupported SQLite type `{declared}`")),
    })
}

/// Postgres `udt_name` (+ `character_maximum_length`) → `ColumnType`.
pub fn pg_type(udt: &str, max_length: Option<i32>) -> Result<ColumnType, String> {
    Ok(match udt {
        "int2" | "int4" => ColumnType::Integer,
        "int8" => ColumnType::BigInt,
        "float4" | "float8" => ColumnType::Real,
        "bool" => ColumnType::Boolean,
        "text" => ColumnType::Text,
        "varchar" | "bpchar" => match max_length {
            Some(n) => ColumnType::Varchar(u32::try_from(n).map_err(|_| format!("invalid length {n}"))?),
            None if udt == "varchar" => ColumnType::Text,
            None => return Err("char without a length is not supported".to_string()),
        },
        "timestamptz" => ColumnType::Timestamp,
        "timestamp" => {
            return Err(
                "`timestamp without time zone` is not supported: it has no zone, so its meaning depends on the \
                        server. Use TIMESTAMPTZ"
                    .to_string(),
            );
        }
        "date" => ColumnType::Date,
        "time" => ColumnType::Time,
        "timetz" => {
            return Err("`time with time zone` is not supported: a time of day has no zone (its meaning changes with daylight saving). Use TIME".to_string());
        }
        "uuid" => ColumnType::Uuid,
        "numeric" => ColumnType::Numeric,
        "json" | "jsonb" => ColumnType::Json,
        "bytea" => ColumnType::Blob,
        other => return Err(format!("unsupported Postgres type `{other}`")),
    })
}

/// An enum type read from the database. The CLI runs once and exits, so the type is leaked
/// to give it the `'static` life that generated code has.
///
/// Refused (a problem, not a guess): a PostgreSQL type name that is not plain lowercase
/// (`KERVAN-E044` would refuse it at build), and values with control characters or backslashes
/// (they would not read back the same everywhere).
pub fn enum_type(type_name: &str, values: Vec<String>) -> Result<ColumnType, String> {
    let plain = |name: &str| {
        let mut chars = name.chars();
        name.len() <= 63
            && chars
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    if !type_name.is_empty() && !plain(type_name) {
        return Err(format!(
            "enum type {type_name:?}: the name must be lowercase letters, digits and _ (it goes into SQL as a cast). Rename the type"
        ));
    }
    if values.is_empty() {
        return Err("an enum without values is not supported".to_string());
    }
    if let Some(bad) = values
        .iter()
        .find(|v| v.chars().any(|c| c.is_control() || c == '\\'))
    {
        return Err(format!("enum value {bad:?} has a control character or a backslash. Rename the value"));
    }
    let values: Vec<&'static str> = values
        .into_iter()
        .map(|v| &*Box::leak(v.into_boxed_str()))
        .collect();
    let ty = Box::leak(Box::new(EnumType {
        type_name: Box::leak(type_name.to_string().into_boxed_str()),
        values: Box::leak(values.into_boxed_slice()),
    }));
    Ok(ColumnType::Enum(ty))
}

/// MySQL / MariaDB `information_schema.columns` → `ColumnType`. `data_type` is the bare name
/// (`int`), `column_type` the full one (`int unsigned`, `tinyint(1)`, `enum('a','b')`).
pub fn mysql_type(data_type: &str, column_type: &str, max_length: Option<u64>) -> Result<ColumnType, String> {
    let column_type = column_type.to_ascii_lowercase();
    let unsigned = column_type.contains("unsigned");
    Ok(match data_type.to_ascii_lowercase().as_str() {
        // MySQL and MariaDB write BOOLEAN as TINYINT(1).
        "tinyint" if column_type.starts_with("tinyint(1)") && !unsigned => ColumnType::Boolean,
        "tinyint" | "smallint" | "mediumint" => ColumnType::Integer,
        "int" | "integer" if unsigned => ColumnType::BigInt,
        "int" | "integer" => ColumnType::Integer,
        "bigint" if unsigned => {
            return Err("BIGINT UNSIGNED is not supported: values above 2^63-1 do not fit a JSON-safe i64.                         Use BIGINT"
                .to_string());
        }
        "bigint" => ColumnType::BigInt,
        "float" | "double" | "real" => ColumnType::Real,
        "decimal" | "numeric" => ColumnType::Numeric,
        "varchar" | "char" => match max_length {
            Some(n) => ColumnType::Varchar(u32::try_from(n).map_err(|_| format!("invalid length {n}"))?),
            None => return Err("a varchar without a length".to_string()),
        },
        "text" | "tinytext" | "mediumtext" | "longtext" => ColumnType::Text,
        "datetime" | "timestamp" => ColumnType::Timestamp,
        "json" => ColumnType::Json,
        "binary" | "varbinary" | "blob" | "tinyblob" | "mediumblob" | "longblob" => ColumnType::Blob,
        "enum" => enum_type("", enum_values(&column_type).ok_or_else(|| format!("cannot read `{column_type}`"))?)?,
        "date" => ColumnType::Date,
        "time" => ColumnType::Time,
        "year" => {
            return Err("`year` is not supported: use SMALLINT for a year, or DATE for a day".to_string());
        }
        other => return Err(format!("unsupported MySQL type `{other}`")),
    })
}

/// `enum('a','it''s')` → `["a", "it's"]`. MySQL doubles a quote inside a value.
fn enum_values(column_type: &str) -> Option<Vec<String>> {
    let inner = column_type.strip_prefix("enum(")?.strip_suffix(')')?;
    let mut values = Vec::new();
    let mut chars = inner.chars().peekable();
    loop {
        if chars.next()? != '\'' {
            return None;
        }
        let mut value = String::new();
        loop {
            match chars.next()? {
                '\'' if chars.peek() == Some(&'\'') => {
                    chars.next();
                    value.push('\'');
                }
                '\'' => break,
                c => value.push(c),
            }
        }
        values.push(value);
        match chars.next() {
            None => return Some(values),
            Some(',') => {}
            Some(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_types() {
        assert_eq!(sqlite_type("INTEGER"), Ok(ColumnType::BigInt));
        assert_eq!(sqlite_type("int"), Ok(ColumnType::Integer));
        assert_eq!(sqlite_type("VARCHAR(50)"), Ok(ColumnType::Varchar(50)));
        assert_eq!(sqlite_type("varchar ( 20 )"), Ok(ColumnType::Varchar(20)));
        assert_eq!(sqlite_type("TIMESTAMP"), Ok(ColumnType::Timestamp));
        assert_eq!(sqlite_type("date"), Ok(ColumnType::Date));
        assert_eq!(sqlite_type("TIME"), Ok(ColumnType::Time));
        assert!(sqlite_type("NUMERIC(10,2)").is_err());
        assert!(sqlite_type("").is_err());
        assert!(sqlite_type("GEOMETRY").is_err());
    }

    #[test]
    fn pg_types() {
        assert_eq!(pg_type("int4", None), Ok(ColumnType::Integer));
        assert_eq!(pg_type("varchar", Some(255)), Ok(ColumnType::Varchar(255)));
        assert_eq!(pg_type("varchar", None), Ok(ColumnType::Text));
        assert_eq!(pg_type("numeric", None), Ok(ColumnType::Numeric));
        assert!(pg_type("timestamp", None).is_err());
        assert_eq!(pg_type("date", None), Ok(ColumnType::Date));
        assert_eq!(pg_type("time", None), Ok(ColumnType::Time));
        assert!(pg_type("timetz", None).is_err());
        assert!(pg_type("point", None).is_err());
    }

    #[test]
    fn mysql_types() {
        assert_eq!(mysql_type("tinyint", "tinyint(1)", None), Ok(ColumnType::Boolean));
        assert_eq!(mysql_type("tinyint", "tinyint", None), Ok(ColumnType::Integer));
        assert_eq!(mysql_type("int", "int unsigned", None), Ok(ColumnType::BigInt));
        assert_eq!(mysql_type("int", "int", None), Ok(ColumnType::Integer));
        assert_eq!(mysql_type("varchar", "varchar(50)", Some(50)), Ok(ColumnType::Varchar(50)));
        assert_eq!(mysql_type("datetime", "datetime(6)", None), Ok(ColumnType::Timestamp));
        assert!(mysql_type("bigint", "bigint unsigned", None).is_err());
        assert_eq!(mysql_type("date", "date", None), Ok(ColumnType::Date));
        assert_eq!(mysql_type("time", "time(6)", None), Ok(ColumnType::Time));
        assert!(mysql_type("year", "year", None).is_err());
        assert!(mysql_type("set", "set('a')", None).is_err());
        let ty = mysql_type("enum", "enum('a','it''s','x,y')", None).unwrap_or(ColumnType::Text);
        assert_eq!(ty.enum_values(), Some(&["a", "it's", "x,y"][..]));
        assert!(mysql_type("enum", "enum('a\\b')", None).is_err());
        assert!(mysql_type("enum", "enum('a'", None).is_err());
    }

    #[test]
    fn enum_types_refuse_unsafe_names_and_values() {
        assert!(enum_type("mood", vec!["a".into()]).is_ok());
        assert!(enum_type("Mood", vec!["a".into()]).is_err());
        assert!(enum_type("m\"x", vec!["a".into()]).is_err());
        assert!(enum_type("mood", vec!["a\nb".into()]).is_err());
        assert!(enum_type("mood", vec![]).is_err());
    }
}
