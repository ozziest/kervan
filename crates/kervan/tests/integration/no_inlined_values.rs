//! No code path writes a value into SQL text: every statement is built by sea-query and sent
//! with `build(..)` (values bound), never `to_string(..)` (values inlined as literals).

#[test]
fn the_library_never_inlines_values() {
    let mut found = Vec::new();
    scan(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
    assert!(found.is_empty(), "value-inlining calls in the library:\n{}", found.join("\n"));
}

fn scan(dir: &std::path::Path, found: &mut Vec<String>) {
    // `to_string(<backend>QueryBuilder)` inlines values; `Expr::cust(format!(..))` would put text
    // into SQL; `raw_sql(` sends unchecked text (allowed only for fixed text in one place).
    const BANNED: &[&str] = &[
        "to_string(PostgresQueryBuilder",
        "to_string(SqliteQueryBuilder",
        "to_string(MysqlQueryBuilder",
        "to_string(sea_query::",
        "Expr::cust(format!",
        "cust_with_values(format!",
        "cust_with_exprs(format!",
        "prepare_constant",
    ];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan(&path, found);
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if BANNED.iter().any(|b| code.contains(b)) {
                found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
            }
            // Fixed savepoint text is the only raw_sql; it takes no values.
            if code.contains("sqlx::raw_sql(") && !code.contains("raw_sql(\"") {
                found.push(format!("{}:{}: raw_sql with non-literal text: {}", path.display(), n + 1, line.trim()));
            }
        }
    }
}
