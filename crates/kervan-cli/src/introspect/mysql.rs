//! MySQL 8.0+ / MariaDB 10.6+: tables, columns and keys from `information_schema` of the
//! connection's database (`DATABASE()`). Names are cast to CHAR: some servers report them as
//! binary strings.

use sqlx::Row;
use sqlx::mysql::{MySqlPool, MySqlPoolOptions};

use super::{ForeignKey, Introspection, assemble, mysql_type};
use kervan::schema::ColumnType;

const COLUMNS: &str = "
    SELECT CAST(c.TABLE_NAME AS CHAR) AS table_name, CAST(c.COLUMN_NAME AS CHAR) AS column_name,
           CAST(c.DATA_TYPE AS CHAR) AS data_type, CAST(c.COLUMN_TYPE AS CHAR) AS column_type,
           CAST(c.IS_NULLABLE AS CHAR) AS is_nullable, CAST(c.CHARACTER_MAXIMUM_LENGTH AS SIGNED) AS max_length
    FROM information_schema.COLUMNS c
    JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME
    WHERE c.TABLE_SCHEMA = DATABASE() AND t.TABLE_TYPE = 'BASE TABLE'
    ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION";

const PRIMARY_KEYS: &str = "
    SELECT CAST(TABLE_NAME AS CHAR) AS table_name, CAST(COLUMN_NAME AS CHAR) AS column_name
    FROM information_schema.KEY_COLUMN_USAGE
    WHERE TABLE_SCHEMA = DATABASE() AND CONSTRAINT_NAME = 'PRIMARY'
    ORDER BY TABLE_NAME, ORDINAL_POSITION";

/// MariaDB writes `JSON` as `LONGTEXT` with a `CHECK (json_valid(col))`.
const MARIADB_JSON_CHECKS: &str = "
    SELECT CAST(TABLE_NAME AS CHAR) AS table_name, CAST(CHECK_CLAUSE AS CHAR) AS check_clause
    FROM information_schema.CHECK_CONSTRAINTS
    WHERE CONSTRAINT_SCHEMA = DATABASE()";

const FOREIGN_KEYS: &str = "
    SELECT CAST(TABLE_NAME AS CHAR) AS table_name, CAST(COLUMN_NAME AS CHAR) AS column_name,
           CAST(REFERENCED_TABLE_NAME AS CHAR) AS ref_table, CAST(REFERENCED_COLUMN_NAME AS CHAR) AS ref_column,
           CAST(CONSTRAINT_NAME AS CHAR) AS constraint_name
    FROM information_schema.KEY_COLUMN_USAGE
    WHERE TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_NAME IS NOT NULL";

async fn connect(url: &str) -> Result<MySqlPool, String> {
    MySqlPoolOptions::new()
        .max_connections(1)
        .connect(&url.replacen("mariadb://", "mysql://", 1))
        .await
        .map_err(|e| format!("cannot connect: {e}"))
}

fn text(row: &sqlx::mysql::MySqlRow, name: &str) -> Result<String, String> {
    row.try_get(name).map_err(|e| e.to_string())
}

pub(crate) async fn read(url: &str) -> Result<Introspection, String> {
    let pool = connect(url).await?;
    let version: String = sqlx::query_scalar("SELECT VERSION()")
        .fetch_one(&pool)
        .await
        .map_err(|e| format!("cannot read the server version: {e}"))?;
    let columns = sqlx::query(COLUMNS)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("cannot read columns: {e}"))?;
    let keys = sqlx::query(PRIMARY_KEYS)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("cannot read primary keys: {e}"))?;
    let json_checks = if version.contains("MariaDB") {
        sqlx::query(MARIADB_JSON_CHECKS)
            .fetch_all(&pool)
            .await
            .map_err(|e| format!("cannot read check constraints: {e}"))?
    } else {
        Vec::new()
    };
    pool.close().await;

    let mut json_columns: Vec<(String, String)> = Vec::new();
    for row in json_checks {
        let clause = text(&row, "check_clause")?;
        if let Some(column) = clause
            .strip_prefix("json_valid(`")
            .and_then(|rest| rest.strip_suffix("`)"))
        {
            json_columns.push((text(&row, "table_name")?, column.to_string()));
        }
    }

    let mut primary_keys: Vec<(String, String)> = Vec::new();
    for row in keys {
        primary_keys.push((text(&row, "table_name")?, text(&row, "column_name")?));
    }

    let mut tables: Vec<(String, Vec<_>)> = Vec::new();
    for row in columns {
        let table = text(&row, "table_name")?;
        let name = text(&row, "column_name")?;
        let data_type = text(&row, "data_type")?;
        let column_type = text(&row, "column_type")?;
        let nullable = text(&row, "is_nullable")? == "YES";
        let max_length: Option<i64> = row.try_get("max_length").map_err(|e| e.to_string())?;
        let ty = if data_type == "longtext" && json_columns.contains(&(table.clone(), name.clone())) {
            Ok(ColumnType::Json)
        } else {
            mysql_type(&data_type, &column_type, max_length.and_then(|n| u64::try_from(n).ok()))
        };
        let entry = (name, ty, nullable);
        match tables.iter_mut().find(|(t, _)| *t == table) {
            Some((_, list)) => list.push(entry),
            None => tables.push((table, vec![entry])),
        }
    }

    let mut out = Introspection::default();
    for (table, raw) in tables {
        let keys: Vec<String> = primary_keys
            .iter()
            .filter(|(t, _)| *t == table)
            .map(|(_, c)| c.clone())
            .collect();
        assemble(&table, raw, &keys, &mut out);
    }
    Ok(out)
}

/// Single-column foreign keys; a key over several columns is skipped.
pub(crate) async fn foreign_keys(url: &str) -> Result<Vec<ForeignKey>, String> {
    let pool = connect(url).await?;
    let rows = sqlx::query(FOREIGN_KEYS)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("cannot read foreign keys: {e}"))?;
    pool.close().await;
    let mut found: Vec<(String, ForeignKey)> = Vec::new();
    for row in rows {
        let key = ForeignKey {
            table: text(&row, "table_name")?,
            column: text(&row, "column_name")?,
            ref_table: text(&row, "ref_table")?,
            ref_column: text(&row, "ref_column")?,
        };
        found.push((text(&row, "constraint_name")?, key));
    }
    Ok(found
        .iter()
        .filter(|(name, key)| {
            found
                .iter()
                .filter(|(other, k)| other == name && k.table == key.table)
                .count()
                == 1
        })
        .map(|(_, key)| key.clone())
        .collect())
}
