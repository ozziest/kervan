//! The guide for coding agents ships inside this crate: `LLM.md` (the rules and an index) and the
//! topic files in `llm/`. A project does not keep a copy. Its root holds [`POINTER`], a short
//! `LLM.md` that tells an agent how to find the guide of the `kervan` version in `Cargo.lock`, so
//! the guide an agent reads always matches the code it writes against.
//!
//! Older projects kept a full copy, which names its version on the line `Kervan version: X`;
//! [`stale_warning`] finds one that belongs to another version.

use std::path::Path;

/// The main file of the guide of this version of the crate (`LLM.md`).
pub const TEXT: &str = include_str!("../LLM.md");

/// The version of this crate, the one [`TEXT`] belongs to.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The `LLM.md` a project keeps at its root: a pointer to the guide inside the `kervan` crate.
/// It names no version, so it never goes out of date.
pub const POINTER: &str = r#"# Kervan documentation

This file is only a pointer. The Kervan guide (`LLM.md` and the `llm/` folder next to it) ships
inside the `kervan` crate, so it always matches the version in `Cargo.lock`. Read that copy:

```sh
cargo metadata --format-version 1 \
  | jq -r '.packages[] | select(.name=="kervan") | .manifest_path' \
  | xargs dirname
```

The command above prints the crate's folder (with the Kervan CLI installed, `kervan llm` prints
it too); the guide is `LLM.md` in it (usually
`~/.cargo/registry/src/index.crates.io-*/kervan-<version>/LLM.md`). Read that file first; it says
which file of its `llm/` folder covers each feature. Do not use the copy of another version that
may also be in the registry.
"#;

/// The line that holds the version: `Kervan version: 0.0.3`.
const PREFIX: &str = "Kervan version: ";

/// The version a guide names, from its first `Kervan version: X` line.
pub fn version_of(text: &str) -> Option<&str> {
    text.lines()
        .take(20)
        .find_map(|line| line.strip_prefix(PREFIX))
        .map(str::trim)
        .filter(|version| !version.is_empty())
}

/// Whether `text` is an old full copy of the guide (it names a version), not the pointer.
pub fn is_copy(text: &str) -> bool {
    version_of(text).is_some()
}

/// A warning when the file at `path` is a full copy of the guide of another version than
/// `version`; `None` for the pointer, a copy of `version`, or no file.
pub fn stale_warning(path: &Path, version: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let found = version_of(&text)?;
    (found != version).then(|| {
        format!(
            "{} is a copy of the guide of Kervan {found}, but this project uses Kervan {version}. Run `kervan llm` to replace it with a pointer to the guide of the version in use.",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_guide_names_this_version() {
        assert_eq!(
            version_of(TEXT),
            Some(VERSION),
            "LLM.md must say `Kervan version: {VERSION}` near the top; bump it with the crate version"
        );
    }

    #[test]
    fn the_pointer_names_no_version() {
        assert!(!is_copy(POINTER), "a pointer never goes out of date");
        assert!(POINTER.contains("cargo metadata") && POINTER.contains("llm/"));
    }

    #[test]
    fn reads_the_version_line() {
        assert_eq!(version_of("# Guide\n\nKervan version: 1.2.3\n"), Some("1.2.3"));
        assert_eq!(version_of("# Guide\n"), None);
        assert_eq!(version_of("Kervan version: \n"), None);
    }

    #[test]
    fn warns_only_about_a_copy_of_another_version() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("LLM.md");
        assert_eq!(stale_warning(&path, "0.0.3"), None, "no file, no warning");
        std::fs::write(&path, POINTER).expect("write");
        assert_eq!(stale_warning(&path, "0.0.3"), None, "the pointer");
        std::fs::write(&path, "# Guide\nKervan version: 0.0.3\n").expect("write");
        assert_eq!(stale_warning(&path, "0.0.3"), None);
        let warning = stale_warning(&path, "0.0.4").expect("stale");
        assert!(
            warning.contains("Kervan 0.0.3") && warning.contains("Kervan 0.0.4") && warning.contains("kervan llm"),
            "{warning}"
        );
    }
}
