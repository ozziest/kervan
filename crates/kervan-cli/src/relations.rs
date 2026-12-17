//! `kervan relations suggest`: Relation drafts from foreign keys. Printed, never written: names
//! are guesses for a human (or an LLM) to fix.

use crate::codegen::module_name;
use crate::introspect::ForeignKey;

/// One `has_one` per foreign key and its `has_many` mirror.
pub fn suggest(keys: &[ForeignKey]) -> String {
    if keys.is_empty() {
        return "// no single-column foreign keys found\n".to_string();
    }
    let mut modules: Vec<String> = keys
        .iter()
        .flat_map(|k| [k.table.clone(), k.ref_table.clone()])
        .collect();
    modules.sort();
    modules.dedup();
    let modules: Vec<String> = modules.iter().map(|m| module_name(m)).collect();

    let mut out = String::from(
        "// Drafts by `kervan relations suggest`. Copy what you need into src/relations.rs and rename\n\
         // freely: names are guesses. Argument order: (name, this table's column, other table's column).\n",
    );
    out.push_str(&format!("use kervan::schema::Relation;\n\nuse crate::schema::{{{}}};\n", modules.join(", ")));
    for key in keys {
        let one = key
            .column
            .strip_suffix("_id")
            .filter(|s| !s.is_empty())
            .unwrap_or(&key.column)
            .to_string();
        let (table, ref_table) = (module_name(&key.table), module_name(&key.ref_table));
        let (column, ref_column) = (key.column.to_ascii_uppercase(), key.ref_column.to_ascii_uppercase());
        out.push_str(&format!(
            "\n/// {t}.{c} → {rt}.{rc}\npub const {T}_{ONE}: Relation = Relation::has_one(\"{one}\", {table}::{column}, {ref_table}::{ref_column});\n",
            t = key.table,
            c = key.column,
            rt = key.ref_table,
            rc = key.ref_column,
            T = key.table.to_ascii_uppercase(),
            ONE = one.to_ascii_uppercase(),
        ));
        out.push_str(&format!(
            "/// {rt}.{rc} ← {t}.{c}\npub const {RT}_{T}: Relation = Relation::has_many(\"{t}\", {ref_table}::{ref_column}, {table}::{column});\n",
            t = key.table,
            c = key.column,
            rt = key.ref_table,
            rc = key.ref_column,
            RT = key.ref_table.to_ascii_uppercase(),
            T = key.table.to_ascii_uppercase(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_both_directions() {
        let key = ForeignKey {
            table: "posts".into(),
            column: "user_id".into(),
            ref_table: "users".into(),
            ref_column: "id".into(),
        };
        let text = suggest(&[key]);
        assert!(text.contains("use crate::schema::{posts, users};"), "{text}");
        assert!(
            text.contains("pub const POSTS_USER: Relation = Relation::has_one(\"user\", posts::USER_ID, users::ID);"),
            "{text}"
        );
        assert!(
            text.contains(
                "pub const USERS_POSTS: Relation = Relation::has_many(\"posts\", users::ID, posts::USER_ID);"
            ),
            "{text}"
        );
    }
}
