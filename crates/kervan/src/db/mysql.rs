//! MySQL 8.0+ and MariaDB 10.6+ (feature `mysql`): connecting, and the session settings every
//! connection must have.
//!
//! Each new connection runs `SET time_zone = '+00:00', sql_mode = '<MODE>'` and then reads both
//! back. A connection whose settings differ is refused, so the server cannot silently:
//! - truncate a value that does not fit (strict mode),
//! - read `".."` as an identifier (`ANSI_QUOTES`) or `\` as a plain character
//!   (`NO_BACKSLASH_ESCAPES`). The raw SQL translator (`raw_mysql.rs`) relies on both.

use std::str::FromStr;

use sqlx::Executor;
use sqlx::mysql::{MySqlConnectOptions, MySqlPool};

/// The session `sql_mode`. Strict, and without `ANSI_QUOTES` / `NO_BACKSLASH_ESCAPES`.
pub(crate) const SQL_MODE: &str =
    "STRICT_ALL_TABLES,NO_ZERO_DATE,NO_ZERO_IN_DATE,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION";

pub(crate) async fn connect(url: &str) -> Result<MySqlPool, sqlx::Error> {
    // sqlx's own session settings are switched off: ours replace them wholesale.
    let options = MySqlConnectOptions::from_str(url)?
        .pipes_as_concat(false)
        .no_engine_substitution(false)
        .timezone(None);
    let pool = super::pool::options::<sqlx::MySql>()
        .after_connect(|connection, _| {
            Box::pin(async move {
                connection
                    .execute(sqlx::AssertSqlSafe(format!("SET time_zone = '+00:00', sql_mode = '{SQL_MODE}'")))
                    .await?;
                check_session(connection).await
            })
        })
        .connect_with(options)
        .await?;
    let version: String = sqlx::query_scalar("SELECT VERSION()")
        .fetch_one(&pool)
        .await?;
    check_version(&version).map_err(sqlx::Error::Configuration)?;
    tracing::info!(target: "kervan", %version, "connected to MySQL");
    Ok(pool)
}

async fn check_session(connection: &mut sqlx::MySqlConnection) -> Result<(), sqlx::Error> {
    let (mode, zone): (String, String) = sqlx::query_as("SELECT @@SESSION.sql_mode, @@SESSION.time_zone")
        .fetch_one(&mut *connection)
        .await?;
    let mut got: Vec<&str> = mode.split(',').collect();
    let mut want: Vec<&str> = SQL_MODE.split(',').collect();
    got.sort_unstable();
    want.sort_unstable();
    if got != want || zone != "+00:00" {
        return Err(sqlx::Error::Configuration(
            format!(
                "MySQL session settings were not applied (sql_mode = {mode:?}, time_zone = {zone:?}); \
                 Kervan needs sql_mode = {SQL_MODE:?} and time_zone = '+00:00'"
            )
            .into(),
        ));
    }
    Ok(())
}

/// MySQL 8.0+ or MariaDB 10.6+.
fn check_version(version: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut numbers = version
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse::<u32>().ok());
    let major = numbers.next().unwrap_or(0);
    let minor = numbers.next().unwrap_or(0);
    let mariadb = version.to_ascii_lowercase().contains("mariadb");
    let ok = if mariadb { (major, minor) >= (10, 6) } else { major >= 8 };
    if ok {
        Ok(())
    } else {
        let need = if mariadb { "MariaDB 10.6" } else { "MySQL 8.0" };
        Err(format!("this server is {version}; Kervan needs {need} or newer").into())
    }
}

#[cfg(test)]
mod tests {
    use super::check_version;

    #[test]
    fn versions() {
        assert!(check_version("8.4.3").is_ok() && check_version("8.0.36-log").is_ok());
        assert!(check_version("5.7.44").is_err());
        assert!(check_version("11.4.2-MariaDB-ubu2404").is_ok() && check_version("10.6.18-MariaDB").is_ok());
        assert!(check_version("10.5.25-MariaDB").is_err());
    }
}
