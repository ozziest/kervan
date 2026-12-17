//! Migrations are plain SQL per backend: migrations/<backend>/*.sql, with sqlx's runtime migrator.

use std::path::Path;

use sqlx::migrate::Migrator;

use crate::kit::db::Db;

pub async fn run(db: &Db) -> Result<(), sqlx::Error> {
    let dir = match db {
        Db::Sqlite(_) => "migrations/sqlite",
        Db::Postgres(_) => "migrations/postgres",
        Db::MySql(_) => "migrations/mysql",
    };
    let migrator = Migrator::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(dir)).await?;
    match db {
        Db::Sqlite(pool) => migrator.run(pool).await?,
        Db::Postgres(pool) => migrator.run(pool).await?,
        Db::MySql(pool) => migrator.run(pool).await?,
    }
    Ok(())
}
