//! Single-column foreign keys, for `kervan relations suggest`.

use sqlx::Row;
use sqlx::postgres::PgPoolOptions;
use sqlx::sqlite::SqlitePoolOptions;

/// `table.column → ref_table.ref_column`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKey {
    pub table: String,
    pub column: String,
    pub ref_table: String,
    pub ref_column: String,
}

pub async fn read_foreign_keys(url: &str) -> Result<Vec<ForeignKey>, String> {
    let mut keys = if url.starts_with("sqlite:") {
        sqlite(url).await?
    } else if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        postgres(url).await?
    } else if super::is_mysql(url) {
        mysql(url).await?
    } else {
        return Err(super::URL_KINDS.to_string());
    };
    keys.sort_by(|a, b| (&a.table, &a.column).cmp(&(&b.table, &b.column)));
    Ok(keys)
}

async fn sqlite(url: &str) -> Result<Vec<ForeignKey>, String> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .map_err(|e| format!("cannot connect: {e}"))?;
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
            .fetch_all(&pool)
            .await
            .map_err(|e| format!("cannot list tables: {e}"))?;
    let mut keys = Vec::new();
    for table in tables {
        let rows = sqlx::query("SELECT id, \"from\", \"table\", \"to\" FROM pragma_foreign_key_list(?)")
            .bind(&table)
            .fetch_all(&pool)
            .await
            .map_err(|e| format!("cannot read foreign keys of {table}: {e}"))?;
        let mut found: Vec<(i64, ForeignKey)> = Vec::new();
        for row in rows {
            let id: i64 = row.try_get("id").map_err(|e| e.to_string())?;
            let ref_table: String = row.try_get("table").map_err(|e| e.to_string())?;
            let to: Option<String> = row.try_get("to").map_err(|e| e.to_string())?;
            // `REFERENCES users` without a column means its primary key.
            let ref_column = match to {
                Some(column) => column,
                None => primary_key(&pool, &ref_table).await?,
            };
            let column: String = row.try_get("from").map_err(|e| e.to_string())?;
            found.push((id, ForeignKey { table: table.clone(), column, ref_table, ref_column }));
        }
        // Multi-column keys share an id: Kervan relations are single-column, skip them.
        for (id, key) in &found {
            if found.iter().filter(|(other, _)| other == id).count() == 1 {
                keys.push(key.clone());
            }
        }
    }
    pool.close().await;
    Ok(keys)
}

async fn primary_key(pool: &sqlx::SqlitePool, table: &str) -> Result<String, String> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info(?) WHERE pk = 1")
        .bind(table)
        .fetch_one(pool)
        .await
        .map_err(|e| format!("cannot read the primary key of {table}: {e}"))
}

const PG_FOREIGN_KEYS: &str = "
    SELECT con.conrelid::regclass::text AS table_name, a.attname::text AS column_name,
           con.confrelid::regclass::text AS ref_table, fa.attname::text AS ref_column
    FROM pg_constraint con
    JOIN pg_namespace n ON n.oid = con.connamespace
    JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = con.conkey[1]
    JOIN pg_attribute fa ON fa.attrelid = con.confrelid AND fa.attnum = con.confkey[1]
    WHERE con.contype = 'f' AND n.nspname = current_schema() AND array_length(con.conkey, 1) = 1";

async fn postgres(url: &str) -> Result<Vec<ForeignKey>, String> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .map_err(|e| format!("cannot connect: {e}"))?;
    let rows = sqlx::query(PG_FOREIGN_KEYS)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("cannot read foreign keys: {e}"))?;
    pool.close().await;
    let mut keys = Vec::new();
    for row in rows {
        keys.push(ForeignKey {
            table: unquote(row.try_get("table_name").map_err(|e| e.to_string())?),
            column: row.try_get("column_name").map_err(|e| e.to_string())?,
            ref_table: unquote(row.try_get("ref_table").map_err(|e| e.to_string())?),
            ref_column: row.try_get("ref_column").map_err(|e| e.to_string())?,
        });
    }
    Ok(keys)
}

/// `regclass::text` quotes names that need it (`"user"`); the schema files use the plain name.
fn unquote(name: String) -> String {
    name.trim_matches('"').to_string()
}

#[cfg(feature = "mysql")]
async fn mysql(url: &str) -> Result<Vec<ForeignKey>, String> {
    super::mysql::foreign_keys(url).await
}

#[cfg(not(feature = "mysql"))]
async fn mysql(_: &str) -> Result<Vec<ForeignKey>, String> {
    Err(super::NO_MYSQL.to_string())
}
