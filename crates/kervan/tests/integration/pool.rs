//! The pool pings a connection only after it has been idle for `PING_AFTER_IDLE`, so a connection
//! the server closed while it sat idle is replaced before a request uses it.

use kervan::Database;
use sqlx::postgres::PgPoolOptions;

use crate::common::DEFAULT_PG_URL;

#[tokio::test]
async fn an_idle_connection_closed_by_the_server_is_replaced() {
    if std::env::var("KERVAN_SKIP_POSTGRES").is_ok_and(|v| v == "1") {
        eprintln!("!!! KERVAN_SKIP_POSTGRES=1: pool test SKIPPED");
        return;
    }
    let url = std::env::var("KERVAN_TEST_POSTGRES_URL").unwrap_or_else(|_| DEFAULT_PG_URL.to_string());
    let Database::Postgres(pool) = Database::connect(&url).await.expect("connect") else {
        panic!("a postgres URL gives a postgres pool");
    };
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&pool)
        .await
        .unwrap();

    // The server closes the connection while it sits idle in the pool.
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let closed: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(pid)
        .fetch_one(&admin)
        .await
        .unwrap();
    assert!(closed);
    tokio::time::sleep(kervan::db::PING_AFTER_IDLE + std::time::Duration::from_millis(200)).await;

    // The ping finds it dead; the query runs on a new connection instead of failing.
    let new_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_ne!(new_pid, pid);
}
