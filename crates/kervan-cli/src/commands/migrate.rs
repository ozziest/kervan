//! `kervan migrate new <name> [--reversible] [--config kervan.toml]`: the next empty migration
//! file in each folder of `[migrations] dirs` (default `["migrations"]`), with the same name in
//! each. Applying them is the app's job: `cargo run -- migrate`.
//!
//! ```toml
//! [migrations]
//! dirs = ["migrations/postgres", "migrations/mysql", "migrations/sqlite"]
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub fn migrate_new(args: &[&str]) -> Result<ExitCode, String> {
    let mut name = None;
    let mut reversible = false;
    let mut config = PathBuf::from("kervan.toml");
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match *arg {
            "--reversible" => reversible = true,
            "--config" => config = PathBuf::from(rest.next().ok_or("--config needs a path")?),
            other if name.is_none() && !other.starts_with('-') => name = Some(other.to_string()),
            other => return Err(format!("unexpected argument `{other}`. {USAGE}")),
        }
    }
    let name = name.ok_or(USAGE)?;
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !plain {
        return Err(format!("`{name}`: a migration name is lowercase letters, digits and _"));
    }
    let base = config.parent().unwrap_or(Path::new("."));
    let dirs = dirs(&config)?;
    let version = dirs
        .iter()
        .map(|dir| latest(&base.join(dir)))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .max()
        .unwrap_or(0)
        + 1;
    let files: Vec<String> = match reversible {
        false => vec![format!("{version:04}_{name}.sql")],
        true => vec![format!("{version:04}_{name}.up.sql"), format!("{version:04}_{name}.down.sql")],
    };
    for dir in &dirs {
        let dir = base.join(dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        for file in &files {
            let path = dir.join(file);
            std::fs::write(&path, format!("-- {}\n", name.replace('_', " ")))
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            println!("created {}", path.display());
        }
    }
    if dirs.len() > 1 {
        println!(
            "\nwrite it for each database: the guide for agents (llm/schema.md in the kervan crate; `kervan llm` prints where) lists the DDL of every type on each one"
        );
    }
    Ok(ExitCode::SUCCESS)
}

const USAGE: &str = "usage: kervan migrate new <name> [--reversible] [--config kervan.toml]";

/// `[migrations] dirs`, or `["migrations"]` without an kervan.toml or without that section.
fn dirs(config: &Path) -> Result<Vec<String>, String> {
    let Ok(text) = std::fs::read_to_string(config) else { return Ok(vec!["migrations".into()]) };
    let doc: toml::Table = text
        .parse()
        .map_err(|e| format!("kervan.toml is not valid TOML: {e}"))?;
    let Some(list) = doc.get("migrations").and_then(|m| m.get("dirs")) else {
        return Ok(vec!["migrations".into()]);
    };
    let dirs: Vec<String> = list
        .as_array()
        .ok_or("kervan.toml: [migrations] dirs must be a list of folders")?
        .iter()
        .map(|v| v.as_str().map(String::from))
        .collect::<Option<_>>()
        .ok_or("kervan.toml: [migrations] dirs must be a list of folders")?;
    if dirs.is_empty() {
        return Err("kervan.toml: [migrations] dirs is empty".into());
    }
    Ok(dirs)
}

/// The highest version in `dir` (0 when it is empty or missing). A file that does not start with
/// a number is an error: sqlx would refuse it too.
fn latest(dir: &Path) -> Result<i64, String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(0) };
    let mut max = 0;
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if !file.ends_with(".sql") {
            continue;
        }
        let version = file
            .split('_')
            .next()
            .and_then(|v| v.parse::<i64>().ok())
            .ok_or_else(|| format!("{}: `{file}` does not start with a version number", dir.display()))?;
        max = max.max(version);
    }
    Ok(max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_version_in_every_folder() {
        let tmp = tempfile::tempdir().expect("tmp");
        let config = tmp.path().join("kervan.toml");
        std::fs::write(&config, "[migrations]\ndirs = [\"m/pg\", \"m/my\"]\n").expect("toml");
        std::fs::create_dir_all(tmp.path().join("m/pg")).expect("dir");
        std::fs::write(tmp.path().join("m/pg/0003_tags.sql"), "").expect("file");
        let path = config.to_str().unwrap_or_default();
        assert_eq!(migrate_new(&["add_birthday", "--config", path]), Ok(ExitCode::SUCCESS));
        assert!(tmp.path().join("m/pg/0004_add_birthday.sql").is_file());
        assert!(tmp.path().join("m/my/0004_add_birthday.sql").is_file());
        assert_eq!(migrate_new(&["tags", "--reversible", "--config", path]), Ok(ExitCode::SUCCESS));
        assert!(tmp.path().join("m/my/0005_tags.up.sql").is_file());
        assert!(tmp.path().join("m/my/0005_tags.down.sql").is_file());
        assert!(migrate_new(&["Bad-Name", "--config", path]).is_err());
        std::fs::write(tmp.path().join("m/pg/init.sql"), "").expect("file");
        assert!(migrate_new(&["x", "--config", path]).is_err(), "a file without a version");
    }
}
