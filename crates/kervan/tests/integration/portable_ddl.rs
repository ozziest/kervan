//! The column table of llm/schema.md ("Migrations for several databases"): every row, applied to
//! each backend with that backend's DDL, works with the schema PostgreSQL pulls (the types in
//! the first column): written, read back unchanged and filtered. The table is read from llm/schema.md,
//! so the document cannot say something this test does not check.

use crate::common::each_backend;
use kervan::prelude::*;
use kervan::schema::{Column, ColumnType, Table};
use serde_json::{Value, json};

/// One row of the table: the type, and its DDL for postgres, mysql and sqlite.
pub struct Row {
    pub ty: ColumnType,
    pub primary_key: bool,
    pub ddl: [String; 3],
}

/// The rows between the `portable-ddl` markers of llm/schema.md.
pub fn rows() -> Vec<Row> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../llm/schema.md");
    let text = std::fs::read_to_string(&path).expect("llm/schema.md");
    let start = text
        .find("<!-- portable-ddl:start -->")
        .expect("start marker");
    let end = text.find("<!-- portable-ddl:end -->").expect("end marker");
    let code = |cell: &str| cell.split('`').nth(1).map(str::to_string);
    text[start..end]
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            let ty_code = code(cells[0]).expect("type");
            let ty = match ty_code.as_str() {
                "Integer" => ColumnType::Integer,
                "BigInt" => ColumnType::BigInt,
                "Real" => ColumnType::Real,
                "Boolean" => ColumnType::Boolean,
                "Text" => ColumnType::Text,
                "Timestamp" => ColumnType::Timestamp,
                "Date" => ColumnType::Date,
                "Time" => ColumnType::Time,
                "Uuid" => ColumnType::Uuid,
                "Numeric" => ColumnType::Numeric,
                "Json" => ColumnType::Json,
                "Blob" => ColumnType::Blob,
                other => match other
                    .strip_prefix("Varchar(")
                    .and_then(|n| n.strip_suffix(')'))
                {
                    Some(n) => ColumnType::Varchar(n.parse().expect("length")),
                    None => panic!("llm/schema.md portable-ddl: unknown type `{other}`"),
                },
            };
            let ddl = |i: usize| code(cells[i]).unwrap_or_else(|| panic!("llm/schema.md portable-ddl: `{line}`"));
            Row { ty, primary_key: cells[0].contains("primary key"), ddl: [ddl(1), ddl(2), ddl(3)] }
        })
        .collect()
}

fn column_name(ty: ColumnType) -> String {
    format!("c_{}", ty.label().split('(').next().unwrap_or_default())
}

fn leak<T>(v: Vec<T>) -> &'static [T] {
    Box::leak(v.into_boxed_slice())
}

/// The table as PostgreSQL pulls it: an `id` key and one nullable column per other row.
fn table() -> Table {
    let mut columns = Vec::new();
    let mut key = None;
    for row in rows() {
        if row.primary_key {
            let id = Column::new("portable", "id", row.ty);
            key = Some(id);
            columns.push(id);
        } else {
            let name: &'static str = Box::leak(column_name(row.ty).into_boxed_str());
            columns.push(Column::new("portable", name, row.ty).nullable());
        }
    }
    Table::new("portable", key.expect("a primary key row"), leak(columns))
}

fn ddl(backend: &str) -> String {
    let i = match backend {
        "postgres" => 0,
        "mysql" => 1,
        _ => 2,
    };
    let columns: Vec<String> = rows()
        .iter()
        .map(|row| match row.primary_key {
            true => format!("id {}", row.ddl[i]),
            false => format!("{} {}", column_name(row.ty), row.ddl[i]),
        })
        .collect();
    format!("CREATE TABLE portable ({})", columns.join(", "))
}

fn sample(ty: ColumnType) -> Value {
    match ty {
        ColumnType::Integer => json!(-7),
        ColumnType::BigInt => json!(1_234_567_890_123_i64),
        ColumnType::Real => json!(1.5),
        ColumnType::Boolean => json!(true),
        ColumnType::Text => json!("long text"),
        ColumnType::Varchar(_) => json!("short"),
        ColumnType::Timestamp => json!("2026-01-02T03:04:05.123456Z"),
        ColumnType::Date => json!("2026-01-02"),
        ColumnType::Time => json!("14:30:15.250000"),
        ColumnType::Uuid => json!("67e55044-10b1-426f-9247-bb680e5fe0c8"),
        ColumnType::Numeric => json!("12.50"),
        ColumnType::Json => json!({ "a": [1, "b"] }),
        _ => Value::Null,
    }
}

#[tokio::test]
async fn the_portable_ddl_runs_the_postgres_schema_on_every_backend() {
    let table: &'static Table = Box::leak(Box::new(table()));
    let fillable: Vec<Column> = table
        .columns
        .iter()
        .copied()
        .filter(|c| c.name != "id")
        .collect();
    each_backend(ddl, |t| {
        let fillable = fillable.clone();
        async move {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api");
            let resource = api.resource("portable", table);
            resource.insert().fillable(fillable.clone());
            resource.show();
            let list = resource.paginate(PerPage { default: 10, min: 1, max: 10 });
            for column in &fillable {
                if !matches!(column.ty, ColumnType::Json | ColumnType::Blob) {
                    list.filter(*column, [Op::Eq]);
                }
            }
            let client = api.build().expect("build").test_client();

            let body: serde_json::Map<String, Value> = fillable
                .iter()
                .map(|c| (c.name.to_string(), sample(c.ty)))
                .collect();
            let r = client
                .post("/api/portable", Value::Object(body.clone()))
                .await;
            assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
            let shown = client.get("/api/portable/1").await;
            for (name, value) in &body {
                assert_eq!(&shown.body[name], value, "[{}] {name} reads back as written", t.name);
            }
            for column in &fillable {
                if matches!(column.ty, ColumnType::Json | ColumnType::Blob) {
                    continue;
                }
                let filter = json!({ column.name: sample(column.ty) }).to_string();
                let r = client
                    .get(&format!("/api/portable?q={}", crate::query::urlencode(&filter)))
                    .await;
                assert_eq!(r.body["pagination"]["total"], 1, "[{}] filter on {}: {}", t.name, column.name, r.text);
            }
            t
        }
    })
    .await;
}
