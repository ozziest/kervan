//! Pool settings shared by every backend: when a connection is checked before it is handed out.
//!
//! sqlx's default (`test_before_acquire(true)`) pings every idle connection before handing it
//! out: one extra round trip to the database on every request. Under load, a connection was
//! returned a few milliseconds earlier, and sqlx already pinged it then (on release, which cannot
//! be turned off), so the second ping only adds latency.
//!
//! A connection that has sat idle for a while is different: the server, a proxy (PgBouncer) or a
//! firewall may have closed it in the meantime. Kervan pings only those, the same rule HikariCP
//! uses (`aliveBypassWindowMs`, 500 ms). A failed ping drops the connection and the pool hands out
//! another one, so the request does not see the error.
//!
//! What is left: if the database restarts while the app is busy, a connection used less than
//! [`PING_AFTER_IDLE`] ago is not pinged, and the one query that runs on it fails (500). sqlx's
//! ping on release then drops that connection, so each dead connection fails at most one query.
//! An app that needs different settings builds its own pool and passes it in:
//! `Database::from(PgPoolOptions::new()...connect(url).await?)`.

use std::time::Duration;

use sqlx::Connection;
use sqlx::pool::PoolOptions;

/// A connection idle for at least this long is pinged before it is handed out.
pub const PING_AFTER_IDLE: Duration = Duration::from_millis(500);

/// Pool options for `DB`: ping on acquire only after [`PING_AFTER_IDLE`].
pub(crate) fn options<DB: sqlx::Database>() -> PoolOptions<DB> {
    PoolOptions::new()
        .test_before_acquire(false)
        .before_acquire(|conn: &mut DB::Connection, meta| {
            Box::pin(async move {
                if meta.idle_for >= PING_AFTER_IDLE {
                    conn.ping().await?;
                }
                Ok(true)
            })
        })
}
