//! The project's copy of `LLM.md`, the guide for coding agents. Each `kervan` crate ships the guide
//! of its version; the right copy is the one inside the `kervan` crate the project builds with,
//! which `cargo metadata` names (from crates.io, git or a local path alike).

use std::path::{Path, PathBuf};
use std::process::Command;

use kervan::serde_json::Value;

/// The `kervan` crate a project builds with.
#[derive(Debug, PartialEq)]
pub struct Located {
    /// The project's root (its workspace root): where its `LLM.md` lives.
    pub root: PathBuf,
    /// The version of `kervan` in `Cargo.lock`.
    pub version: String,
    /// The folder of that `kervan` crate, which holds its `LLM.md`.
    pub crate_dir: PathBuf,
}

/// Runs `cargo metadata` in `dir` and finds the `kervan` crate.
pub fn locate(dir: &Path) -> Result<Located, String> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1"])
        .current_dir(dir)
        .output()
        .map_err(|e| format!("cannot run `cargo metadata`: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "`cargo metadata` failed; run this inside your project:\n{}",
            String::from_utf8_lossy(&output.stderr).trim_end()
        ));
    }
    let metadata: Value = kervan::serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("cannot read the output of `cargo metadata`: {e}"))?;
    from_metadata(&metadata)
}

/// [`locate`] on the JSON of `cargo metadata --format-version 1`.
pub fn from_metadata(metadata: &Value) -> Result<Located, String> {
    let root = metadata["workspace_root"]
        .as_str()
        .ok_or("`cargo metadata` has no workspace_root")?;
    let mut found: Vec<(&str, &str)> = metadata["packages"]
        .as_array()
        .map(|packages| {
            packages
                .iter()
                .filter(|p| p["name"] == "kervan")
                .filter_map(|p| Some((p["version"].as_str()?, p["manifest_path"].as_str()?)))
                .collect()
        })
        .unwrap_or_default();
    found.dedup();
    match found.as_slice() {
        [(version, manifest)] => Ok(Located {
            root: PathBuf::from(root),
            version: (*version).to_string(),
            crate_dir: Path::new(manifest)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
        }),
        [] => Err("this project does not depend on the `kervan` crate".to_string()),
        many => Err(format!(
            "this project builds with more than one `kervan` crate ({}); keep one version in Cargo.toml",
            many.iter().map(|(v, _)| *v).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Copies the guide of the `kervan` crate in use to `<root>/LLM.md`. Returns what it did.
pub fn update(located: &Located) -> Result<String, String> {
    let source = located.crate_dir.join("LLM.md");
    let text = std::fs::read_to_string(&source).map_err(|_| {
        format!(
            "kervan {} has no LLM.md in its crate (only later versions ship it); raise the kervan version in Cargo.toml",
            located.version
        )
    })?;
    let target = located.root.join("LLM.md");
    let before = std::fs::read_to_string(&target).ok();
    if before.as_deref() == Some(text.as_str()) {
        return Ok(format!("LLM.md is already the guide of Kervan {}", located.version));
    }
    std::fs::write(&target, &text).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    let from = before.as_deref().map(|old| {
        kervan::guide::version_of(old)
            .unwrap_or("an older version")
            .to_string()
    });
    Ok(match from {
        Some(from) => format!("LLM.md updated: Kervan {from} → {}", located.version),
        None => format!("LLM.md written: the guide of Kervan {}", located.version),
    })
}

/// The warning `kervan schema check` prints when the project's `LLM.md` is not the guide of the
/// `kervan` crate it builds with. `None` when it is, without a copy, or outside a Cargo project.
pub fn stale_warning(dir: &Path) -> Option<String> {
    let located = locate(dir).ok()?;
    kervan::guide::stale_warning(&located.root.join("LLM.md"), &located.version)
}
