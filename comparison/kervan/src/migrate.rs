//! Migrations are plain SQL per backend (Kervan has no migration tool; this uses sqlx's runtime
//! migrator, no macros). After changing them: run `cargo run -- migrate`, then `kervan schema pull`.

use std::path::Path;

use kervan::Database;
use sqlx::migrate::Migrator;

pub async fn run(db: &Database) -> Result<(), kervan::Error> {
    let dir = match db {
        Database::Sqlite(_) => "migrations/sqlite",
        Database::Postgres(_) => "migrations/postgres",
        _ => "migrations/mysql",
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let migrator = Migrator::new(path)
        .await
        .map_err(|e| kervan::Error::Config(format!("cannot read migrations: {e}")))?;
    let result = match db {
        Database::Sqlite(pool) => migrator.run(pool).await,
        Database::Postgres(pool) => migrator.run(pool).await,
        #[cfg(feature = "mysql")]
        Database::MySql(pool) => migrator.run(pool).await,
        _ => return Err(kervan::Error::Config("this backend needs a feature of the golden crate".into())),
    };
    result.map_err(|e| kervan::Error::Config(format!("migration failed: {e}")))
}
