//! `kervan.toml`:
//!
//! ```toml
//! [database]
//! url_env = "DATABASE_URL"   # read the URL from this variable (`.env` is loaded first)
//! # url = "sqlite://app.db"  # or write it here; exactly one of the two
//!
//! [schema]
//! out = "src/schema"                   # where generated files go
//! exclude = ["_sqlx_migrations"]       # tables to skip
//!
//! [structs]                            # optional: typed structs, one name per table
//! users = "User"
//! ```

use std::path::{Path, PathBuf};

pub struct Config {
    pub database_url: String,
    pub out: PathBuf,
    pub exclude: Vec<String>,
    /// `[structs]`: when present, `schema pull` writes a typed struct per table.
    pub structs: Option<crate::structs::Names>,
}

/// Reads `--config <path>` (default `kervan.toml`) from `args`, then the file.
pub fn load(args: &[&str]) -> Result<Config, String> {
    let path = match args {
        [] => PathBuf::from("kervan.toml"),
        ["--config", path] => PathBuf::from(path),
        other => return Err(format!("unexpected arguments: {other:?}. expected: [--config kervan.toml]")),
    };
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new("."));
    // `.env` next to kervan.toml, if present. Variables already set in the environment win.
    let _ = dotenvy::from_path(base.join(".env"));
    parse(&text, base)
}

pub fn parse(text: &str, base: &Path) -> Result<Config, String> {
    let doc: toml::Table = text
        .parse()
        .map_err(|e| format!("kervan.toml is not valid TOML: {e}"))?;
    let database = doc
        .get("database")
        .and_then(|v| v.as_table())
        .ok_or("kervan.toml: missing [database]")?;
    let database_url =
        match (database.get("url").and_then(|v| v.as_str()), database.get("url_env").and_then(|v| v.as_str())) {
            (Some(url), None) => url.to_string(),
            (None, Some(var)) => {
                std::env::var(var).map_err(|_| format!("kervan.toml: url_env = \"{var}\", but {var} is not set"))?
            }
            _ => return Err("kervan.toml: set exactly one of [database] url or url_env".into()),
        };
    let schema = doc.get("schema").and_then(|v| v.as_table());
    let out = schema
        .and_then(|s| s.get("out"))
        .and_then(|v| v.as_str())
        .unwrap_or("src/schema");
    let exclude = schema
        .and_then(|s| s.get("exclude"))
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_else(|| vec!["_sqlx_migrations".to_string()]);
    let structs = structs_of(&doc)?;
    Ok(Config { database_url, out: base.join(out), exclude, structs })
}

/// The `[structs]` section of an `kervan.toml` text (`None` when it has none).
pub fn structs(text: &str) -> Result<Option<crate::structs::Names>, String> {
    let doc: toml::Table = text
        .parse()
        .map_err(|e| format!("kervan.toml is not valid TOML: {e}"))?;
    structs_of(&doc)
}

fn structs_of(doc: &toml::Table) -> Result<Option<crate::structs::Names>, String> {
    Ok(match doc.get("structs") {
        None => None,
        Some(toml::Value::Table(table)) => {
            let mut names = crate::structs::Names::new();
            for (key, value) in table {
                let name = value
                    .as_str()
                    .ok_or_else(|| format!("kervan.toml: [structs] {key} must be a string, like {key} = \"Name\""))?;
                names.insert(key.clone(), name.to_string());
            }
            Some(names)
        }
        Some(_) => return Err("kervan.toml: structs must be a table: [structs]".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_literal_url() {
        let c =
            parse("[database]\nurl = \"sqlite://x.db\"\n[schema]\nout = \"gen\"\nexclude = [\"a\"]", Path::new("/p"));
        let c = c.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.database_url, "sqlite://x.db");
        assert_eq!(c.out, PathBuf::from("/p/gen"));
        assert_eq!(c.exclude, ["a"]);
    }

    #[test]
    fn rejects_ambiguous_url() {
        assert!(parse("[database]\nurl = \"a\"\nurl_env = \"B\"", Path::new(".")).is_err());
        assert!(parse("[database]", Path::new(".")).is_err());
        assert!(parse("[database]\nurl_env = \"KERVAN_CLI_SURELY_UNSET\"", Path::new(".")).is_err());
    }

    #[test]
    fn reads_structs() {
        let c = parse("[database]\nurl = \"sqlite://x.db\"\n[structs]\nusers = \"User\"", Path::new("."));
        let c = c.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.structs.and_then(|s| s.get("users").cloned()).as_deref(), Some("User"));
        assert!(structs("[structs]\nusers = 1").is_err());
        assert_eq!(structs("").ok(), Some(None));
    }
}
