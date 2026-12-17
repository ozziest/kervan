//! The arguments of your app's binary, in one place: `main.rs` ends with
//!
//! ```ignore
//! kervan::cli::run(db, "migrations", |db| my_api::build(config, db, state)).await
//! ```
//!
//! | Arguments | What happens |
//! |---|---|
//! | (none) or `serve` | builds the app and serves until SIGTERM or Ctrl-C |
//! | `migrate [status \| revert]` | applies (or shows, or reverts) the migrations, then exits; the app is not built |
//! | `kervan routes \| openapi \| search \| inspect \| mcp ..` | prints facts about the app, then exits (`BuiltApp::run`) |
//! | `help`, `--help`, `-h` | prints this list |
//!
//! Anything else is an error, so a mistyped command never starts a server.

use crate::app::BuiltApp;
use crate::db::Database;
use crate::error::{BuildErrors, Error};

/// The usage text `help` prints.
pub const USAGE: &str = "usage:
  <app>                                       serve (also: <app> serve)
  <app> migrate [status | revert]             apply, list or revert the migrations, then exit
  <app> kervan routes [--explain \"<METHOD> <path>\"] [--json]
  <app> kervan openapi                        print the OpenAPI document
  <app> kervan search create | reindex <name> | check
  <app> kervan inspect [last | last-error | <id>]
  <app> kervan mcp tools | serve <profile>
  <app> help";

/// Runs the command in the process arguments (see the module docs).
pub async fn run<S, F>(db: Database, migrations: &str, build: F) -> Result<(), Error>
where
    S: Send + Sync + 'static,
    F: FnOnce(Database) -> Result<BuiltApp<S>, BuildErrors>,
{
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_args(&args, db, migrations, build).await
}

/// [`run`] with the arguments given (for tests).
pub async fn run_args<S, F>(args: &[String], db: Database, migrations: &str, build: F) -> Result<(), Error>
where
    S: Send + Sync + 'static,
    F: FnOnce(Database) -> Result<BuiltApp<S>, BuildErrors>,
{
    match args.first().map(String::as_str) {
        None | Some("serve") if args.len() <= 1 => build(db)?.serve().await,
        Some("migrate") => {
            crate::migrate::Migrations::new(migrations)
                .command(&db, &args[1..])
                .await
        }
        Some("kervan") => build(db)?.run_args(args).await,
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(Error::Config(format!("unknown command `{}`.\n{USAGE}", args.join(" ")))),
    }
}
