//! Migrations: plain SQL files, applied in order by sqlx's migrator and recorded in the
//! `_sqlx_migrations` table.
//!
//! A folder holds `<version>_<name>.sql` files (`0001_init.sql`), or a pair
//! `<version>_<name>.up.sql` / `.down.sql` when the change can be reverted. Versions are numbers;
//! they run in ascending order. An applied file must never change: its checksum is recorded.
//!
//! ```rust,no_run
//! # async fn run(db: kervan::Database) -> Result<(), kervan::Error> {
//! // main.rs: `cargo run -- migrate [status | revert]` instead of serving.
//! let args: Vec<String> = std::env::args().skip(1).collect();
//! if args.first().map(String::as_str) == Some("migrate") {
//!     return kervan::migrate::Migrations::new("migrations").command(&db, &args[1..]).await;
//! }
//! # Ok(()) }
//! ```

use std::path::PathBuf;

use sqlx::migrate::{Migrate, MigrateError, Migrator};

use crate::db::Database;
use crate::error::Error;

/// The table where applied migrations are recorded (`kervan schema pull` skips it).
pub const TABLE: &str = "_sqlx_migrations";

/// The migrations in one folder.
#[derive(Debug, Clone)]
pub struct Migrations {
    dir: PathBuf,
}

/// One migration and whether the database has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationStatus {
    pub version: i64,
    pub name: String,
    pub applied: bool,
    /// It has a `.down.sql`, so `revert` can undo it.
    pub reversible: bool,
}

/// Runs `$body` with `$pool` bound to the backend's pool.
macro_rules! on_pool {
    ($db:expr, |$pool:ident| $body:expr) => {
        match $db {
            Database::Sqlite($pool) => $body,
            Database::Postgres($pool) => $body,
            #[cfg(feature = "mysql")]
            Database::MySql($pool) => $body,
        }
    };
}

impl Migrations {
    /// The folder, relative to the working directory (`cargo run` runs in the crate's folder).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    async fn migrator(&self) -> Result<Migrator, Error> {
        if !self.dir.is_dir() {
            return Err(Error::Config(format!("migrations: no folder {}", self.dir.display())));
        }
        Migrator::new(self.dir.clone())
            .await
            .map_err(|e| explain(&e))
    }

    /// Every migration in the folder, and whether it is applied.
    pub async fn status(&self, db: &Database) -> Result<Vec<MigrationStatus>, Error> {
        let migrator = self.migrator().await?;
        let applied: Vec<i64> = on_pool!(db, |pool| {
            let mut conn = pool.acquire().await?;
            conn.ensure_migrations_table(TABLE)
                .await
                .map_err(|e| explain(&e))?;
            conn.list_applied_migrations(TABLE)
                .await
                .map_err(|e| explain(&e))?
                .into_iter()
                .map(|m| m.version)
                .collect()
        });
        let mut list: Vec<MigrationStatus> = migrator
            .iter()
            .filter(|m| m.migration_type.is_up_migration())
            .map(|m| MigrationStatus {
                version: m.version,
                name: m.description.to_string(),
                applied: applied.contains(&m.version),
                reversible: migrator
                    .iter()
                    .any(|d| d.version == m.version && d.migration_type.is_down_migration()),
            })
            .collect();
        list.sort_by_key(|m| m.version);
        Ok(list)
    }

    /// Applies every migration that is not applied yet, in order, and returns them. Each runs
    /// in a transaction on PostgreSQL and SQLite; MySQL commits every DDL statement at once, so
    /// a failure there leaves the migration half applied (`Dirty`).
    pub async fn run(&self, db: &Database) -> Result<Vec<MigrationStatus>, Error> {
        let before = self.status(db).await?;
        let migrator = self.migrator().await?;
        on_pool!(db, |pool| migrator.run(pool).await.map_err(|e| explain(&e))?);
        Ok(before.into_iter().filter(|m| !m.applied).collect())
    }

    /// Reverts the last applied migration with its `.down.sql`, and returns it. Refused when it
    /// has no `.down.sql`: nothing is reverted then.
    pub async fn revert(&self, db: &Database) -> Result<MigrationStatus, Error> {
        let status = self.status(db).await?;
        let applied: Vec<&MigrationStatus> = status.iter().filter(|m| m.applied).collect();
        let Some(last) = applied.last() else {
            return Err(Error::Config("migrations: nothing to revert, no migration is applied".into()));
        };
        if !last.reversible {
            return Err(Error::Config(format!(
                "migrations: {:04}_{} has no .down.sql, so it cannot be reverted. fix: write a new migration that undoes it",
                last.version, last.name
            )));
        }
        let target = applied.iter().rev().nth(1).map_or(0, |m| m.version);
        let migrator = self.migrator().await?;
        on_pool!(db, |pool| migrator.undo(pool, target).await.map_err(|e| explain(&e))?);
        Ok(MigrationStatus { applied: false, ..(*last).clone() })
    }

    /// `migrate` (apply), `migrate status` or `migrate revert`: does it and prints what happened.
    pub async fn command(&self, db: &Database, args: &[String]) -> Result<(), Error> {
        let line = |m: &MigrationStatus| format!("{:04}_{}", m.version, m.name);
        match args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [] => {
                let applied = self.run(db).await?;
                if applied.is_empty() {
                    println!("migrations: nothing to apply");
                }
                for m in &applied {
                    println!("applied   {}", line(m));
                }
            }
            ["status"] => {
                for m in self.status(db).await? {
                    let state = if m.applied { "applied" } else { "pending" };
                    println!("{state:<9} {}", line(&m));
                }
            }
            ["revert"] => println!("reverted  {}", line(&self.revert(db).await?)),
            other => {
                return Err(Error::Config(format!(
                    "migrate: unknown arguments {other:?}. usage: migrate [status | revert]"
                )));
            }
        }
        Ok(())
    }
}

/// sqlx's error with what to do about it.
fn explain(error: &MigrateError) -> Error {
    let fix = match error {
        MigrateError::VersionMismatch(_) => " fix: never edit an applied migration; put the change in a new one",
        MigrateError::VersionMissing(_) => " fix: restore the file; an applied migration must stay in the folder",
        MigrateError::Dirty(_) => {
            " fix: finish or undo its statements by hand (MySQL does not roll back DDL), then delete its row from _sqlx_migrations"
        }
        _ => "",
    };
    Error::Config(format!("migrations: {error}.{fix}"))
}
