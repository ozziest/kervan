//! `kervan::cli::run_args`: migrate without building the app, kervan commands, help, and an
//! unknown command that never serves.

use kervan::cli::run_args;
use kervan::prelude::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

async fn sqlite(dir: &tempfile::TempDir) -> Database {
    Database::connect(&format!("sqlite://{}", dir.path().join("cli.db").display()))
        .await
        .expect("sqlite")
}

fn never_built(_: Database) -> Result<kervan::BuiltApp<()>, kervan::BuildErrors> {
    panic!("the app was built")
}

fn built(db: Database) -> Result<kervan::BuiltApp<()>, kervan::BuildErrors> {
    Api::new(AppConfig::default(), db, ()).build()
}

#[tokio::test]
async fn migrate_runs_without_building_the_app() {
    let dir = tempfile::tempdir().expect("dir");
    let migrations = dir.path().join("migrations");
    std::fs::create_dir(&migrations).expect("mkdir");
    std::fs::write(migrations.join("0001_init.sql"), "CREATE TABLE notes (id INTEGER PRIMARY KEY)").expect("write");
    let db = sqlite(&dir).await;
    let path = migrations.to_string_lossy().to_string();
    run_args(&args(&["migrate"]), db.clone(), &path, never_built)
        .await
        .expect("migrate");
    run_args(&args(&["migrate", "status"]), db.clone(), &path, never_built)
        .await
        .expect("status");
    let tables: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM sqlite_master WHERE name = 'notes'")
        .fetch_one(match &db {
            Database::Sqlite(pool) => pool,
            _ => unreachable!(),
        })
        .await
        .expect("count");
    assert_eq!(tables.0, 1);
}

#[tokio::test]
async fn kervan_commands_help_and_unknown_commands() {
    let dir = tempfile::tempdir().expect("dir");
    let db = sqlite(&dir).await;
    run_args(&args(&["kervan", "routes"]), db.clone(), "migrations", built)
        .await
        .expect("routes");
    run_args(&args(&["help"]), db.clone(), "migrations", never_built)
        .await
        .expect("help");
    for typo in [&["migrat"][..], &["serve", "now"], &["--port", "3001"]] {
        let error = run_args(&args(typo), db.clone(), "migrations", never_built)
            .await
            .expect_err("an unknown command is an error, not a server");
        assert!(error.to_string().contains("usage:"), "{error}");
    }
}
