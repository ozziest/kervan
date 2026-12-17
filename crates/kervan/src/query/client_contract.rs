//! The contract with `kervan-client`: every filter the client's tests build
//! (`kervan-client/test/contract/filters.json`) parses here, and means what the client says it
//! means. When the client or this parser changes, one side's test fails until both agree.

use serde_json::Value;

use super::{Filters, Op, parse_filter};
use crate::schema::{Column, ColumnType, Table};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../kervan-client/test/contract/filters.json");

const ID: Column = Column::new("t", "id", ColumnType::BigInt);
const INTEGERS: [&str; 10] = ["a", "b", "c", "d", "e", "f", "g", "h", "n", "n2"];
const TEXTS: [&str; 4] = ["s", "s2", "s3", "s4"];
const COLUMNS: [Column; 15] = [
    ID,
    Column::new("t", "a", ColumnType::Integer),
    Column::new("t", "b", ColumnType::Integer),
    Column::new("t", "c", ColumnType::Integer),
    Column::new("t", "d", ColumnType::Integer),
    Column::new("t", "e", ColumnType::Integer),
    Column::new("t", "f", ColumnType::Integer),
    Column::new("t", "g", ColumnType::Integer),
    Column::new("t", "h", ColumnType::Integer),
    Column::new("t", "n", ColumnType::Integer).nullable(),
    Column::new("t", "n2", ColumnType::Integer).nullable(),
    Column::new("t", "s", ColumnType::Text),
    Column::new("t", "s2", ColumnType::Text),
    Column::new("t", "s3", ColumnType::Text),
    Column::new("t", "s4", ColumnType::Text),
];
const TABLE: Table = Table::new("t", ID, &COLUMNS);

const ALL: [Op; 16] = [
    Op::Eq,
    Op::NotEq,
    Op::Gt,
    Op::Gte,
    Op::Lt,
    Op::Lte,
    Op::Like,
    Op::NotLike,
    Op::ILike,
    Op::NotILike,
    Op::In,
    Op::NotIn,
    Op::Between,
    Op::NotBetween,
    Op::Null,
    Op::NotNull,
];

#[test]
fn every_client_filter_means_what_the_client_says() {
    let text = std::fs::read_to_string(FILE).unwrap_or_else(|e| panic!("cannot read {FILE}: {e}"));
    let cases: Vec<Value> = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{FILE}: {e}"));
    assert!(cases.len() >= 10, "{FILE} has too few cases");
    let mut filters = Filters::new();
    for column in COLUMNS.iter().filter(|c| c.name != "id") {
        let text = TEXTS.contains(&column.name);
        assert!(text || INTEGERS.contains(&column.name));
        let ops: Vec<Op> = ALL
            .iter()
            .copied()
            .filter(|op| text || !op.is_like())
            .collect();
        filters.column(*column, ops);
    }
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap_or("?");
        let q = case["q"].to_string();
        let parsed = parse_filter(&q, &TABLE, &filters)
            .unwrap_or_else(|_| panic!("the server refuses the client's filter `{name}`: {q}"));
        let meaning = parsed.describe();
        if meaning != case["meaning"].as_str().unwrap_or("") {
            wrong.push(format!("`{name}`: {q}\n  client: {}\n  server: {meaning}", case["meaning"]));
        }
    }
    assert!(wrong.is_empty(), "the server reads these differently:\n{}", wrong.join("\n"));
}
