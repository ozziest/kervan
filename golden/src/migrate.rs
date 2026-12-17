//! Migrations are plain SQL, one folder per backend with the same file names (llm/schema.md says
//! how to write each type on each backend). After adding one: `cargo run -- migrate`, then
//! `kervan schema pull`.

use kervan::Database;
use kervan::db::Backend;
use kervan::migrate::Migrations;

// docs:start migrations
/// The folder for this database. Absolute, so tests find it from any working directory.
pub fn migrations(db: &Database) -> Migrations {
    let backend = match db.backend() {
        Backend::Sqlite => "sqlite",
        Backend::Postgres => "postgres",
        _ => "mysql",
    };
    Migrations::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations")
            .join(backend),
    )
}
// docs:end migrations
