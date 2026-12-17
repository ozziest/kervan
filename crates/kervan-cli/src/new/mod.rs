//! `kervan new <name>`: a project skeleton that compiles, in the golden project's layout.

mod files;

use std::path::{Path, PathBuf};

/// Writes the skeleton into `dir/<name>`. Refuses an existing non-empty directory.
/// The project depends on `kervan` from crates.io, at this CLI's version, or on the local
/// `kervan` crate at `kervan_path`.
pub fn create(dir: &Path, name: &str, kervan_path: Option<&Path>) -> Result<PathBuf, String> {
    let valid = !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !valid {
        return Err(format!("`{name}` is not a valid crate name: use lowercase letters, digits, `_` and `-`"));
    }
    let root = dir.join(name);
    if root.exists()
        && std::fs::read_dir(&root)
            .map(|mut d| d.next().is_some())
            .unwrap_or(true)
    {
        return Err(format!("{} already exists and is not empty; refusing to write into it", root.display()));
    }
    let crate_name = name.replace('-', "_");
    for (path, content) in files::all(name, &crate_name, kervan_path) {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&target, content).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    }
    Ok(root)
}
