/// The type of a column, as written by `kervan schema pull`.
///
/// It decides how client values are converted before they reach SQL (`kervan::value::to_typed`)
/// and how database values are turned into JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    /// 32-bit integer. Postgres `INT2`/`INT4`, SQLite `INT`.
    Integer,
    /// 64-bit integer. Postgres `INT8`, SQLite `INTEGER`.
    BigInt,
    /// Floating point. Postgres `FLOAT4`/`FLOAT8`, SQLite `REAL`.
    Real,
    /// `true`/`false`. SQLite stores 0/1.
    Boolean,
    /// Unbounded text.
    Text,
    /// Text with a maximum length in characters.
    Varchar(u32),
    /// A point in time. Postgres `TIMESTAMPTZ`; SQLite stores fixed-width UTC text.
    /// JSON form: RFC 3339 in UTC with microseconds (`2026-01-02T03:04:05.000000Z`).
    Timestamp,
    /// A calendar day with no time and no time zone (a birthday is the same day everywhere).
    /// Postgres and MySQL `DATE`; SQLite `DATE`, stored as text. JSON form: `2026-01-02`.
    /// Years 1000–9999 on every backend (MySQL's supported range).
    Date,
    /// A time of day with no date and no time zone, `00:00:00` to `23:59:59.999999`. Postgres
    /// `TIME`, MySQL `TIME(6)`; SQLite `TIME`, stored as fixed-width text. JSON form:
    /// `14:30:00.000000` (always this width).
    Time,
    /// UUID. SQLite stores text.
    Uuid,
    /// Exact decimal. JSON form is a **string** so no precision is lost.
    Numeric,
    /// Any JSON value. SQLite stores text.
    Json,
    /// Binary data. Not accepted from JSON clients.
    Blob,
    /// One of a fixed list of text values. JSON form is the text, compared exactly (case
    /// included). See [`EnumType`].
    Enum(&'static EnumType),
}

/// The values of an enum column.
#[derive(Debug, PartialEq, Eq)]
pub struct EnumType {
    /// PostgreSQL `CREATE TYPE .. AS ENUM`: the type's name, a plain lowercase name
    /// (`KERVAN-E044` otherwise). MySQL `ENUM(..)` and SQLite: empty.
    pub type_name: &'static str,
    /// The allowed values, in the database's order.
    pub values: &'static [&'static str],
}

impl ColumnType {
    /// The Rust source form used by generated code, e.g. `ColumnType::Varchar(50)`.
    pub fn code(&self) -> String {
        match self {
            ColumnType::Varchar(n) => format!("ColumnType::Varchar({n})"),
            // `{:?}` writes a Rust string literal: quotes and backslashes are escaped.
            ColumnType::Enum(EnumType { type_name, values }) => format!(
                "ColumnType::Enum(&EnumType {{ type_name: {type_name:?}, values: &[{}] }})",
                values
                    .iter()
                    .map(|v| format!("{v:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            other => format!("ColumnType::{other:?}"),
        }
    }

    /// Short lowercase name for messages and `--explain`.
    pub fn label(&self) -> String {
        match self {
            ColumnType::Varchar(n) => format!("varchar({n})"),
            ColumnType::Enum(_) => "enum".to_string(),
            other => format!("{other:?}").to_lowercase(),
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self, ColumnType::Text | ColumnType::Varchar(_))
    }

    /// The allowed values of an `Enum`; `None` for other types.
    pub fn enum_values(&self) -> Option<&'static [&'static str]> {
        match self {
            ColumnType::Enum(e) => Some(e.values),
            _ => None,
        }
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, ColumnType::Integer | ColumnType::BigInt)
    }
}

#[cfg(test)]
mod tests {
    use super::{ColumnType, EnumType};

    #[test]
    fn enum_code_is_a_rust_literal_with_every_quote_escaped() {
        let ty = ColumnType::Enum(&EnumType { type_name: "mood", values: &["a", "it's \"ok\"", "back\\slash"] });
        assert_eq!(
            ty.code(),
            r#"ColumnType::Enum(&EnumType { type_name: "mood", values: &["a", "it's \"ok\"", "back\\slash"] })"#
        );
        assert_eq!(ty.label(), "enum");
        assert_eq!(ColumnType::Text.enum_values(), None);
    }
}
