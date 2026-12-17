use sqlx::Row;
use sqlx::sqlite::SqlitePoolOptions;

use super::{Introspection, assemble, sqlite_type};

pub(crate) async fn read(url: &str) -> Result<Introspection, String> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .map_err(|e| format!("cannot connect: {e}"))?;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .map_err(|e| format!("cannot list tables: {e}"))?;

    let mut out = Introspection::default();
    for table in tables {
        let rows = sqlx::query("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?) ORDER BY cid")
            .bind(&table)
            .fetch_all(&pool)
            .await
            .map_err(|e| format!("cannot read columns of {table}: {e}"))?;
        let mut raw = Vec::new();
        let mut primary_keys = Vec::new();
        for row in rows {
            let name: String = row.try_get("name").map_err(|e| e.to_string())?;
            let declared: String = row.try_get("type").map_err(|e| e.to_string())?;
            let not_null: i64 = row.try_get("notnull").map_err(|e| e.to_string())?;
            let pk: i64 = row.try_get("pk").map_err(|e| e.to_string())?;
            if pk > 0 {
                primary_keys.push(name.clone());
            }
            // A primary key is never NULL for Kervan's purposes (INTEGER PRIMARY KEY is the rowid).
            raw.push((name, sqlite_type(&declared), not_null == 0 && pk == 0));
        }
        assemble(&table, raw, &primary_keys, &mut out);
    }
    pool.close().await;
    Ok(out)
}
