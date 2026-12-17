//! The guide for coding agents (`LLM.md` and `llm/`). Each `kervan` crate ships the guide of its
//! version; the right one is inside the `kervan` crate the project builds with, which
//! `cargo metadata` names (from crates.io, git or a local path alike). The project's own `LLM.md`
//! is only a pointer to it.

use std::path::{Path, PathBuf};
use std::process::Command;

use kervan::serde_json::Value;

/// The `kervan` crate a project builds with.
#[derive(Debug, PartialEq)]
pub struct Located {
    /// The project's root (its workspace root): where its pointer `LLM.md` lives.
    pub root: PathBuf,
    /// The version of `kervan` in `Cargo.lock`.
    pub version: String,
    /// The folder of that `kervan` crate, which holds its guide (`LLM.md`, `llm/`).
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

/// `kervan llm`: the folder of the guide that matches `Cargo.lock`, and the pointer `LLM.md` in
/// the project's root, written when there is none or when the file there is an old full copy of
/// the guide. A file there that is neither (the project's own notes) is left alone.
pub fn update(located: &Located) -> Result<String, String> {
    if !located.crate_dir.join("LLM.md").is_file() {
        return Err(format!(
            "kervan {} has no LLM.md in its crate (only later versions ship it); raise the kervan version in Cargo.toml",
            located.version
        ));
    }
    let mut out = format!(
        "The guide of Kervan {}: {}\nRead LLM.md there first; it says which file of llm/ covers each feature.",
        located.version,
        located.crate_dir.display()
    );
    let target = located.root.join("LLM.md");
    let note = match std::fs::read_to_string(&target).ok() {
        None => Some("LLM.md written: a pointer to the guide of the kervan version in use".to_string()),
        Some(old) if kervan::guide::is_copy(&old) => Some(format!(
            "LLM.md replaced: it was a copy of the guide of Kervan {}; it is now a pointer to the guide of the kervan version in use",
            kervan::guide::version_of(&old).unwrap_or("another version")
        )),
        Some(_) => None,
    };
    if let Some(note) = note {
        std::fs::write(&target, kervan::guide::POINTER)
            .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        out = format!("{note}\n{out}");
    }
    Ok(out)
}

/// The warning `kervan schema check` prints when the project's `LLM.md` is an old full copy of the
/// guide of another `kervan` version. `None` when it is, without a copy, or outside a Cargo project.
pub fn stale_warning(dir: &Path) -> Option<String> {
    let located = locate(dir).ok()?;
    kervan::guide::stale_warning(&located.root.join("LLM.md"), &located.version)
}
