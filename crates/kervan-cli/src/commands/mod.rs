//! The `kervan` subcommands.

mod check;
mod llm;
mod migrate;
mod new;
mod pull;
mod relations;
mod routes;

pub use check::check;
pub use llm::llm;
pub use migrate::migrate_new;
pub use new::new;
pub use pull::pull;
pub use relations::relations_suggest;
pub use routes::routes;

use crate::config::Config;
use crate::{codegen, config, introspect};

/// Reads the database and generates files. Shared by `pull` and `check`.
async fn generated(args: &[&str]) -> Result<(Config, Vec<(String, String)>, Vec<String>), String> {
    let config = config::load(args)?;
    let found = introspect::read(&config.database_url, &config.exclude).await?;
    let files = codegen::generate_with(&found.tables, config.structs.as_ref())
        .map_err(|problems| report("cannot generate the schema", &problems))?;
    Ok((config, files, found.problems))
}

fn report(title: &str, problems: &[String]) -> String {
    let mut out = format!("error: {title}:");
    for problem in problems {
        out.push_str(&format!("\n  - {problem}"));
    }
    out
}
