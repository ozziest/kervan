//! `?q=` on a search endpoint: the parsed filter → the engine's `SearchFilter`.

use serde_json::Value;

use super::SearchFilter;
use crate::error::Halt;
use crate::query::{Connector, Filter, FilterField, FilterValue, Op};
use crate::schema::{Column, ColumnType};
use crate::value::SqlValue;

/// The operators a search endpoint may open on `column` (`KERVAN-E051`): only types the
/// engine stores as the database compares them. Numbers compare; booleans, text, enums and
/// UUIDs only match exactly. Dates and times compare (the documents hold their fixed-width text,
/// so text order is their order). Other types (timestamps, decimals, JSON) cannot be filtered here.
pub(crate) fn engine_ops(column: Column) -> &'static [Op] {
    const NUMBER: &[Op] = &[
        Op::Eq,
        Op::NotEq,
        Op::Gt,
        Op::Gte,
        Op::Lt,
        Op::Lte,
        Op::In,
        Op::NotIn,
        Op::Between,
        Op::NotBetween,
        Op::Null,
        Op::NotNull,
    ];
    const EXACT: &[Op] = &[Op::Eq, Op::NotEq, Op::In, Op::NotIn, Op::Null, Op::NotNull];
    match column.ty {
        ColumnType::Integer | ColumnType::BigInt | ColumnType::Real | ColumnType::Date | ColumnType::Time => NUMBER,
        ColumnType::Boolean | ColumnType::Text | ColumnType::Varchar(_) | ColumnType::Uuid | ColumnType::Enum(_) => {
            EXACT
        }
        _ => &[],
    }
}

/// The engine form of a checked filter. Fails only on a value the build checks keep out.
pub(crate) fn to_engine(filter: &Filter) -> Result<SearchFilter, Halt> {
    Ok(match filter {
        Filter::Group(connector, items) => {
            let items = items.iter().map(to_engine).collect::<Result<_, _>>()?;
            match connector {
                Connector::And => SearchFilter::All(items),
                Connector::Or => SearchFilter::Any(items),
            }
        }
        Filter::Cond(cond) => {
            let FilterField::Column(column) = cond.field else {
                return Err(Halt::internal("a search filter on a related table"));
            };
            let values = match &cond.value {
                FilterValue::None => Vec::new(),
                FilterValue::One(v) => vec![json(v)?],
                FilterValue::Two(a, b) => vec![json(a)?, json(b)?],
                FilterValue::Many(vs) => vs.iter().map(json).collect::<Result<_, _>>()?,
            };
            SearchFilter::Cond { column, op: cond.op, values }
        }
    })
}

/// A typed value as the documents store it (the row's JSON).
pub(crate) fn json(value: &SqlValue) -> Result<Value, Halt> {
    Ok(match value {
        SqlValue::Int(Some(n)) => Value::from(*n),
        SqlValue::BigInt(Some(n)) => Value::from(*n),
        SqlValue::Double(Some(n)) => Value::from(*n),
        SqlValue::Bool(Some(b)) => Value::from(*b),
        SqlValue::String(Some(s)) => Value::from(s.as_str()),
        SqlValue::Uuid(Some(u)) => Value::from(u.to_string()),
        SqlValue::ChronoDate(Some(d)) => Value::from(crate::value::format_date(d)),
        SqlValue::ChronoTime(Some(t)) => Value::from(crate::value::format_time(t)),
        SqlValue::Enum(sea_query::OptionEnum::Some(e)) => Value::from(e.value.to_string()),
        other => return Err(Halt::internal(format!("a search filter value of an unsupported type: {other:?}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_types_the_engine_compares_like_the_database() {
        let at = |ty| engine_ops(Column::new("t", "c", ty));
        assert!(at(ColumnType::BigInt).contains(&Op::Gt));
        assert!(!at(ColumnType::Text).contains(&Op::Gt), "keyword order is not the collation");
        assert!(!at(ColumnType::Text).contains(&Op::Like));
        assert!(at(ColumnType::Timestamp).is_empty());
        assert!(at(ColumnType::Numeric).is_empty());
    }
}
