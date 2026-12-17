//! `LLM.md`, the guide for coding agents, ships inside this crate. A project keeps a copy at its
//! root (`kervan new` writes it, `kervan llm` refreshes it). The copy names its version on the
//! line `Kervan version: X`, so a copy older than the `kervan` crate in use can be found.

use std::path::Path;

/// The guide of this version of the crate.
pub const TEXT: &str = include_str!("../LLM.md");

/// The version of this crate, the one [`TEXT`] belongs to.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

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

/// A warning when the guide at `path` is not the guide of `version`; `None` when it is, or when
/// there is no file there (a project may delete its copy).
pub fn stale_warning(path: &Path, version: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let found = version_of(&text).unwrap_or("an older version");
    (found != version).then(|| {
        format!(
            "{} is the guide of Kervan {found}, but this project uses Kervan {version}. Run `kervan llm` to update it.",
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
    fn reads_the_version_line() {
        assert_eq!(version_of("# Guide\n\nKervan version: 1.2.3\n"), Some("1.2.3"));
        assert_eq!(version_of("# Guide\n"), None);
        assert_eq!(version_of("Kervan version: \n"), None);
    }

    #[test]
    fn warns_only_about_another_version() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("LLM.md");
        assert_eq!(stale_warning(&path, "0.0.3"), None, "no file, no warning");
        std::fs::write(&path, "# Guide\nKervan version: 0.0.3\n").expect("write");
        assert_eq!(stale_warning(&path, "0.0.3"), None);
        let warning = stale_warning(&path, "0.0.4").expect("stale");
        assert!(
            warning.contains("Kervan 0.0.3") && warning.contains("Kervan 0.0.4") && warning.contains("kervan llm"),
            "{warning}"
        );
        std::fs::write(&path, "# Guide\n").expect("write");
        assert!(
            stale_warning(&path, "0.0.4")
                .expect("no line")
                .contains("an older version")
        );
    }
}
