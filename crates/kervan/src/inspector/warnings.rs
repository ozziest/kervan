//! Warnings on an entry: slow queries, and the same SQL run many times in one request (often
//! an N+1: one query per row of an earlier result).

use std::time::Duration;

use super::entry::{Query, millis};

/// The same SQL text this many times in one request is reported.
pub(crate) const REPEATED: usize = 5;

pub(crate) fn of(queries: &[Query], slow: Duration) -> Vec<String> {
    let mut out = Vec::new();
    for query in queries.iter().filter(|q| q.took >= slow) {
        out.push(format!("slow query ({} ms, limit {} ms): {}", millis(query.took), millis(slow), query.sql));
    }
    let mut counted: Vec<(&str, usize)> = Vec::new();
    for query in queries {
        match counted.iter_mut().find(|(sql, _)| *sql == query.sql) {
            Some((_, n)) => *n += 1,
            None => counted.push((&query.sql, 1)),
        }
    }
    for (sql, n) in counted.into_iter().filter(|(_, n)| *n >= REPEATED) {
        out.push(format!("same query {n} times (N+1?): {sql}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(sql: &str, ms: u64) -> Query {
        Query { sql: sql.into(), took: Duration::from_millis(ms), ok: true }
    }

    #[test]
    fn slow_and_repeated() {
        let mut queries = vec![q("SELECT a", 150), q("SELECT b", 1)];
        queries.extend((0..REPEATED).map(|_| q("SELECT c WHERE id = $1", 1)));
        assert_eq!(
            of(&queries, Duration::from_millis(100)),
            ["slow query (150 ms, limit 100 ms): SELECT a", "same query 5 times (N+1?): SELECT c WHERE id = $1"]
        );
        assert!(of(&queries[..2], Duration::from_secs(1)).is_empty());
    }
}
