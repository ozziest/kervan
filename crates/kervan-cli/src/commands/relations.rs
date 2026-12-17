use std::process::ExitCode;

use crate::{config, introspect, relations};

/// `kervan relations suggest`: prints Relation drafts from the database's foreign keys.
pub async fn relations_suggest(args: &[&str]) -> Result<ExitCode, String> {
    let config = config::load(args)?;
    let mut keys = introspect::read_foreign_keys(&config.database_url).await?;
    keys.retain(|k| !config.exclude.contains(&k.table) && !config.exclude.contains(&k.ref_table));
    print!("{}", relations::suggest(&keys));
    Ok(ExitCode::SUCCESS)
}
