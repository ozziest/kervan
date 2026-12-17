use sqlx::Row;
use sqlx::postgres::PgPoolOptions;

use super::{Introspection, assemble, enum_type, pg_type};

const COLUMNS: &str = "
    SELECT c.table_schema::text AS table_schema, c.table_name::text AS table_name, c.column_name::text AS column_name, c.udt_name::text AS udt_name, c.udt_schema::text AS udt_schema,
           c.is_nullable::text AS is_nullable, c.character_maximum_length::int4 AS max_length
    FROM information_schema.columns c
    JOIN information_schema.tables t ON t.table_schema = c.table_schema AND t.table_name = c.table_name
    WHERE c.table_schema = current_schema() AND t.table_type = 'BASE TABLE'
    ORDER BY c.table_name, c.ordinal_position";

const PRIMARY_KEYS: &str = "
    SELECT kcu.table_name::text AS table_name, kcu.column_name::text AS column_name
    FROM information_schema.table_constraints tc
    JOIN information_schema.key_column_usage kcu
      ON tc.constraint_name = kcu.constraint_name AND tc.table_schema = kcu.table_schema AND tc.table_name = kcu.table_name
    WHERE tc.constraint_type = 'PRIMARY KEY' AND tc.table_schema = current_schema()
    ORDER BY kcu.table_name, kcu.ordinal_position";

/// Every enum type and its labels, in the declared order.
const ENUMS: &str = "
    SELECT n.nspname::text AS type_schema, t.typname::text AS type_name, e.enumlabel::text AS label
    FROM pg_type t
    JOIN pg_enum e ON e.enumtypid = t.oid
    JOIN pg_namespace n ON n.oid = t.typnamespace
    ORDER BY n.nspname, t.typname, e.enumsortorder";

pub(crate) async fn read(url: &str) -> Result<Introspection, String> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .map_err(|e| format!("cannot connect: {e}"))?;
    let columns = sqlx::query(COLUMNS)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("cannot read columns: {e}"))?;
    let keys = sqlx::query(PRIMARY_KEYS)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("cannot read primary keys: {e}"))?;
    let enum_rows = sqlx::query(ENUMS)
        .fetch_all(&pool)
        .await
        .map_err(|e| format!("cannot read enum types: {e}"))?;
    pool.close().await;

    // (schema, type) → labels
    let mut enums: Vec<((String, String), Vec<String>)> = Vec::new();
    for row in enum_rows {
        let key = (
            row.try_get("type_schema").map_err(|e| e.to_string())?,
            row.try_get("type_name").map_err(|e| e.to_string())?,
        );
        let label: String = row.try_get("label").map_err(|e| e.to_string())?;
        match enums.iter_mut().find(|(k, _)| *k == key) {
            Some((_, labels)) => labels.push(label),
            None => enums.push((key, vec![label])),
        }
    }

    let mut primary_keys: Vec<(String, String)> = Vec::new();
    for row in keys {
        primary_keys.push((
            row.try_get("table_name").map_err(|e| e.to_string())?,
            row.try_get("column_name").map_err(|e| e.to_string())?,
        ));
    }

    let mut tables: Vec<(String, Vec<_>)> = Vec::new();
    for row in columns {
        let table: String = row.try_get("table_name").map_err(|e| e.to_string())?;
        let name: String = row.try_get("column_name").map_err(|e| e.to_string())?;
        let udt: String = row.try_get("udt_name").map_err(|e| e.to_string())?;
        let nullable: String = row.try_get("is_nullable").map_err(|e| e.to_string())?;
        let max_length: Option<i32> = row.try_get("max_length").map_err(|e| e.to_string())?;
        let udt_schema: String = row.try_get("udt_schema").map_err(|e| e.to_string())?;
        let ty = match enums
            .iter()
            .find(|((s, t), _)| *s == udt_schema && *t == udt)
        {
            Some(((s, _), _)) if s != "public" && *s != table_schema(&row)? => {
                Err(format!("enum type {s}.{udt} is in another schema; Kervan casts to it by its plain name"))
            }
            Some((_, labels)) => enum_type(&udt, labels.clone()),
            None => pg_type(&udt, max_length),
        };
        let entry = (name, ty, nullable == "YES");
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

fn table_schema(row: &sqlx::postgres::PgRow) -> Result<String, String> {
    row.try_get("table_schema").map_err(|e| e.to_string())
}
