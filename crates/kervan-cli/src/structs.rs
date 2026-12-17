//! The typed structs `kervan schema pull` appends to each table file when `kervan.toml` has a
//! `[structs]` section:
//!
//! ```toml
//! [structs]
//! users = "User"     # the struct name is written by hand: plural → singular is never guessed
//! ```
//!
//! Each table gets a row struct (`User`, every column) and a form struct (`UserForm`, every
//! column as `Option`: `None` means "not sent").

use std::collections::BTreeMap;

use kervan::schema::ColumnType;

use crate::codegen::module_name;
use crate::introspect::TableDef;

/// `[structs]`: table name → struct name.
pub type Names = BTreeMap<String, String>;

/// The Rust type of a non-null column.
fn rust_type(ty: ColumnType) -> &'static str {
    match ty {
        ColumnType::Integer => "i32",
        ColumnType::BigInt => "i64",
        ColumnType::Real => "f64",
        ColumnType::Boolean => "bool",
        ColumnType::Text | ColumnType::Varchar(_) => "String",
        ColumnType::Timestamp => "kervan::types::DateTime<kervan::types::Utc>",
        ColumnType::Date => "kervan::types::NaiveDate",
        ColumnType::Time => "kervan::types::NaiveTime",
        ColumnType::Uuid => "kervan::types::Uuid",
        ColumnType::Numeric => "kervan::types::Decimal",
        ColumnType::Json => "kervan::serde_json::Value",
        ColumnType::Blob => "Vec<u8>",
        // The value as text; `type.enum` already refused anything not in the list.
        ColumnType::Enum(_) => "String",
    }
}

/// Checks `[structs]` against the tables: every table has a name, every name is an
/// `UpperCamelCase` identifier used once, and no name points at a table that is not there.
pub fn check(tables: &[TableDef], names: &Names) -> Vec<String> {
    let mut problems = Vec::new();
    for table in tables {
        match names.get(&table.name) {
            None => problems.push(format!(
                "{}: [structs] in kervan.toml has no struct name for this table. Add a line: {} = \"<Name>\"",
                table.name, table.name
            )),
            Some(name) if !is_type_name(name) => problems.push(format!(
                "{}: the struct name {name:?} must be UpperCamelCase `A-Z a-z 0-9`, starting with a capital letter",
                table.name
            )),
            Some(_) => {}
        }
    }
    let mut seen: Vec<&String> = Vec::new();
    for (table, name) in names {
        if !tables.iter().any(|t| t.name == *table) {
            problems.push(format!("[structs] {table} = {name:?}: there is no table `{table}` (or it is excluded)"));
        }
        if seen.contains(&name) {
            problems.push(format!("[structs]: the struct name {name:?} is used twice"));
        }
        seen.push(name);
    }
    problems
}

fn is_type_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase()) && chars.all(|c| c.is_ascii_alphanumeric())
}

/// The struct code appended to a table file. `consts` are the column consts, in column order.
pub fn code(table: &TableDef, name: &str, consts: &[String]) -> String {
    let fields: Vec<(String, String, &String)> = table
        .columns
        .iter()
        .zip(consts)
        .map(|(column, konst)| {
            let base = rust_type(column.ty);
            let ty = if column.nullable { format!("Option<{base}>") } else { base.to_string() };
            (module_name(&column.name.to_ascii_lowercase()), ty, konst)
        })
        .collect();
    let width = fields.iter().map(|(f, _, _)| f.len()).max().unwrap_or(0);
    let pad = |f: &str| " ".repeat(width - f.len());

    let mut out = format!(
        "\n/// One row of `{t}`, every column typed: `let row: {name} = ctx.item.read()?;`.\n\
         #[derive(Debug, Clone, PartialEq)]\npub struct {name} {{\n",
        t = table.name
    );
    for (field, ty, _) in &fields {
        out.push_str(&format!("    pub {field}: {}{ty},\n", pad(field)));
    }
    out.push_str(&format!(
        "}}\n\nimpl kervan::FromRecord for {name} {{\n    fn from_record(r: &kervan::Record) -> Result<Self, kervan::Halt> {{\n        Ok(Self {{\n"
    ));
    for (field, _, konst) in &fields {
        out.push_str(&format!("            {field}: {}r.column({konst})?,\n", pad(field)));
    }
    out.push_str(&format!(
        "        }})\n    }}\n}}\n\nimpl kervan::Row for {name} {{\n    const TABLE: &'static Table = &TABLE;\n}}\n"
    ));

    out.push_str(&format!(
        "\n/// The sent fields of a `{t}` form: `None` = not sent. `ctx.form.read()?` / `ctx.form.write(&..)`.\n\
         #[derive(Debug, Clone, Default, PartialEq)]\npub struct {name}Form {{\n",
        t = table.name
    ));
    for (field, ty, _) in &fields {
        out.push_str(&format!("    pub {field}: {}Option<{ty}>,\n", pad(field)));
    }
    out.push_str(&format!(
        "}}\n\nimpl kervan::FromRecord for {name}Form {{\n    fn from_record(r: &kervan::Record) -> Result<Self, kervan::Halt> {{\n        Ok(Self {{\n"
    ));
    for (field, _, konst) in &fields {
        out.push_str(&format!("            {field}: {}r.sent({konst})?,\n", pad(field)));
    }
    out.push_str(&format!(
        "        }})\n    }}\n}}\n\nimpl kervan::IntoRecord for {name}Form {{\n    fn write_into(&self, r: &mut kervan::Record) {{\n"
    ));
    for (field, _, konst) in &fields {
        out.push_str(&format!("        r.put({konst}, &self.{field});\n"));
    }
    out.push_str("    }\n}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::introspect::ColumnDef;

    fn table(name: &str) -> TableDef {
        TableDef {
            name: name.into(),
            primary_key: "id".into(),
            columns: vec![
                ColumnDef { name: "id".into(), ty: ColumnType::BigInt, nullable: false },
                ColumnDef { name: "type".into(), ty: ColumnType::Text, nullable: true },
            ],
        }
    }

    #[test]
    fn every_table_needs_a_good_unique_name() {
        let tables = [table("users"), table("posts")];
        let names = |pairs: &[(&str, &str)]| -> Names {
            pairs
                .iter()
                .map(|(t, n)| (t.to_string(), n.to_string()))
                .collect()
        };
        assert!(check(&tables, &names(&[("users", "User"), ("posts", "Post")])).is_empty());
        let problems = check(&tables, &names(&[("users", "user"), ("posts", "User"), ("gone", "User")]));
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].contains("UpperCamelCase") && problems.iter().any(|p| p.contains("used twice")));
        assert!(check(&tables, &names(&[("users", "User")]))[0].contains("posts = \"<Name>\""));
    }

    #[test]
    fn code_types_and_keywords() {
        let code = code(&table("users"), "User", &["ID".into(), "TYPE".into()]);
        assert!(code.contains("pub struct User {\n    pub id:     i64,\n    pub r#type: Option<String>,\n}"), "{code}");
        assert!(code.contains("pub r#type: Option<Option<String>>,"));
        assert!(code.contains("r.put(TYPE, &self.r#type);"));
    }
}
