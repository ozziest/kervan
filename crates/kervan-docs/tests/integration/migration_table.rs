//! The column table of the website's Migrations page is the one in llm/schema.md ("Migrations for several databases"), which the
//! portable DDL tests apply to every database. A change to one without the other fails here.

fn read(path: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The lines of the first table that starts with `| ColumnType |` after `after`.
fn table(text: &str, after: &str) -> Vec<String> {
    let start = text
        .find(after)
        .unwrap_or_else(|| panic!("`{after}` not found"));
    text[start..]
        .lines()
        .skip_while(|l| !l.starts_with("| ColumnType |"))
        .take_while(|l| l.starts_with('|'))
        .map(String::from)
        .collect()
}

#[test]
fn the_website_shows_the_tested_table() {
    let llm = table(&read("llm/schema.md"), "<!-- portable-ddl:start -->");
    let site = table(&read("website/content/02-core-concepts/09-migrations.md"), "## Column types");
    assert!(llm.len() > 10, "{llm:?}");
    assert_eq!(site, llm, "copy the table from llm/schema.md to the Migrations page");
}
