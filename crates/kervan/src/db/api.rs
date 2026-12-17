//! What hooks and custom handlers call on `ctx.db`.

use serde_json::Value;

use super::Db;
use crate::error::Halt;
use crate::query::{SelectQuery, write};
use crate::record::Record;
use crate::schema::Table;
use crate::value::to_typed;

impl Db {
    /// All rows of the query.
    pub async fn all(&self, query: &SelectQuery) -> Result<Vec<Record>, Halt> {
        self.fetch_rows(
            &query.select_stmt(),
            super::decode::Shape { table: query.table(), extra: query.pivot_columns() },
        )
        .await
    }

    /// The first row, or `None`.
    pub async fn first(&self, query: &SelectQuery) -> Result<Option<Record>, Halt> {
        let mut query = query.clone();
        query.limit(1);
        Ok(self.all(&query).await?.into_iter().next())
    }

    /// True when the query matches at least one row.
    pub async fn exists(&self, query: &SelectQuery) -> Result<bool, Halt> {
        Ok(self.first(query).await?.is_some())
    }

    /// `COUNT(*)` of the query (ignores order, limit and offset).
    pub async fn count(&self, query: &SelectQuery) -> Result<u64, Halt> {
        let n = self.fetch_count(&query.count_stmt()).await?;
        u64::try_from(n).map_err(|_| Halt::internal(format!("COUNT(*) returned a negative number: {n}")))
    }

    /// `INSERT`: the stored row (`RETURNING *`; on MySQL read back in the same transaction). Every key of `values` must be a column of
    /// `table`, and every value must fit its column type (500 otherwise: this is code, not client
    /// input; validate client data with `kervan::form` first).
    pub async fn insert(&self, table: &'static Table, values: &Record) -> Result<Record, Halt> {
        self.insert_row(table, values).await
    }

    /// `UPDATE .. WHERE pk = id`: the stored row, or `None` when no row has that id.
    /// With no values, nothing runs and the current row is returned.
    pub async fn update(
        &self,
        table: &'static Table,
        id: impl Into<Value>,
        values: &Record,
    ) -> Result<Option<Record>, Halt> {
        let pk = pk_value(table, &id.into())?;
        self.update_row(table, &pk, values, &crate::etag::WriteGuard::default())
            .await
    }

    /// `DELETE .. WHERE pk = id`. Returns how many rows were deleted (0 or 1).
    pub async fn delete(&self, table: &'static Table, id: impl Into<Value>) -> Result<u64, Halt> {
        let pk = pk_value(table, &id.into())?;
        self.execute(&write::delete(table, &pk, &crate::etag::WriteGuard::default()))
            .await
    }
}

fn pk_value(table: &Table, id: &Value) -> Result<crate::value::SqlValue, Halt> {
    to_typed(table.primary_key, id)
        .map_err(|e| Halt::internal(format!("id for {} is invalid: {}", table.primary_key.qualified(), e.message())))
}

impl Db {
    /// Raw SQL, for what `SelectQuery` cannot say (joins, `GROUP BY`, window functions):
    ///
    /// ```ignore
    /// let rows = ctx.db.raw(
    ///     "SELECT u.id, COUNT(p.id) AS posts FROM users u LEFT JOIN posts p ON p.user_id = u.id \
    ///      WHERE u.age >= $1 GROUP BY u.id",
    ///     [json!(18)],
    /// ).await?;
    /// ```
    ///
    /// - The SQL is a `&'static str`: text written in code. Client data never becomes SQL text;
    ///   it goes in `params`, bound as `$1`, `$2` ... on both backends.
    /// - The number of params must equal the highest `$N` in the SQL (500 otherwise, before
    ///   anything runs).
    /// - Rows come back by the types the database reports (`Record` keyed by column name).
    ///   Nothing checks them against the schema; a type without a JSON form is a 500 that says
    ///   to cast it (`::text`).
    /// - It runs in the request transaction when there is one, like every `ctx.db` call. It
    ///   skips everything Kervan adds to its own queries: soft delete, parent links, views.
    pub async fn raw(&self, sql: &'static str, params: impl IntoIterator<Item = Value>) -> Result<Vec<Record>, Halt> {
        let params = raw_params(sql, params)?;
        self.raw_rows(sql, params).await
    }

    /// `raw` for `INSERT`/`UPDATE`/`DELETE` without `RETURNING`: the number of affected rows.
    pub async fn raw_execute(&self, sql: &'static str, params: impl IntoIterator<Item = Value>) -> Result<u64, Halt> {
        let params = raw_params(sql, params)?;
        self.raw_affected(sql, params).await
    }
}

/// Converts the params and checks their count against the highest `$N` of the SQL.
fn raw_params(sql: &str, params: impl IntoIterator<Item = Value>) -> Result<Vec<super::bind::RawParam>, Halt> {
    let values: Vec<Value> = params.into_iter().collect();
    let highest = highest_placeholder(sql);
    if highest != values.len() {
        return Err(Halt::internal(format!(
            "raw SQL uses ${highest} as its highest placeholder but got {} param(s). fix: pass one value per $N. SQL: {sql}",
            values.len()
        )));
    }
    if sql.contains('?') && highest == 0 {
        return Err(Halt::internal(format!("raw SQL uses `?`; write $1, $2 .. on every backend. SQL: {sql}")));
    }
    values
        .iter()
        .enumerate()
        .map(|(i, v)| super::bind::RawParam::from_json(i, v))
        .collect()
}

/// The highest `$N` outside string literals.
fn highest_placeholder(sql: &str) -> usize {
    let bytes = sql.as_bytes();
    let (mut i, mut highest, mut quoted) = (0, 0, false);
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => quoted = !quoted,
            b'$' if !quoted => {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if let Ok(n) = sql[start..end].parse::<usize>() {
                    highest = highest.max(n);
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    highest
}

#[cfg(test)]
mod tests {
    use super::highest_placeholder;

    #[test]
    fn counts_placeholders_outside_literals() {
        assert_eq!(highest_placeholder("SELECT 1"), 0);
        assert_eq!(highest_placeholder("SELECT * FROM t WHERE a = $1 AND b = $2"), 2);
        assert_eq!(highest_placeholder("SELECT '$9' WHERE a = $1 OR b = $1"), 1);
        assert_eq!(highest_placeholder("SELECT $10"), 10);
    }
}
