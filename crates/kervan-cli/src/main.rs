//! `kervan`: the Kervan command line.
//!
//! ```text
//! kervan schema pull [--config kervan.toml]        write src/schema/*.rs from the database
//! kervan schema check [--config kervan.toml]       compare src/schema with the database (exit 1 on drift)
//! kervan new <name> [--kervan-path <path>]         a project skeleton in ./<name>
//! kervan llm                                       print where the guide of the kervan crate in use is
//! kervan migrate new <name> [--reversible] [--config kervan.toml]
//!                                                  the next empty migration in each [migrations] folder
//! kervan relations suggest [--config kervan.toml]  print Relation drafts from foreign keys
//! kervan routes [--explain "<METHOD> <path>"] [--json]
//!                                                  run the app (`cargo run -- kervan routes ..`) and print its routes
//! ```

use std::process::ExitCode;

use kervan_cli::commands;

const USAGE: &str = "usage:
  kervan new <name> [--kervan-path <path>]
  kervan llm
  kervan migrate new <name> [--reversible] [--config kervan.toml]
  kervan schema pull [--config kervan.toml]
  kervan schema check [--config kervan.toml]
  kervan relations suggest [--config kervan.toml]
  kervan routes [--explain \"<METHOD> <path>\"] [--json]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("error: cannot start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["schema", "pull", rest @ ..] => runtime.block_on(commands::pull(rest)),
        ["schema", "check", rest @ ..] => runtime.block_on(commands::check(rest)),
        ["new", rest @ ..] => commands::new(rest),
        ["llm", rest @ ..] => commands::llm(rest),
        ["migrate", "new", rest @ ..] => commands::migrate_new(rest),
        ["relations", "suggest", rest @ ..] => runtime.block_on(commands::relations_suggest(rest)),
        ["routes", ..] => commands::routes(&args[1..]),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
