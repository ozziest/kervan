//! `website/site.toml`: settings that are not page content.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::BuildError;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    /// The product name, shown in the header and page titles.
    pub title: String,
    /// One sentence for search engines and link previews.
    pub description: String,
    /// The repository URL. Empty hides the GitHub link.
    #[serde(default)]
    pub github: String,
    /// The folder the site is served from: empty at the root of a domain, `/kervan` for a subfolder such as `https://example.github.io/kervan/`.
    /// Empty when the site is served from the root of its domain.
    #[serde(default)]
    pub base_path: String,
    /// Header links, in order.
    #[serde(default)]
    pub nav: Vec<NavLink>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NavLink {
    pub label: String,
    /// A content file (`01-getting-started/01-introduction.md`) or a site path (`/LLM.md`).
    pub href: String,
}

impl SiteConfig {
    pub fn load(path: &Path, shown_as: &Path) -> Result<Self, BuildError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| BuildError::new(shown_as, format!("cannot read the site settings: {e}")))?;
        let config: Self =
            toml::from_str(&text).map_err(|e| BuildError::new(shown_as, format!("invalid site settings: {e}")))?;
        check_base_path(&config.base_path).map_err(|e| BuildError::new(shown_as, e))?;
        Ok(config)
    }
}

/// Empty, or `/a` or `/a/b`: starts with `/`, no `/` at the end, and only `a-z`, `0-9`, `-`, `_`, `.`
/// in each part. The value goes into every URL of the site, so nothing else is accepted.
fn check_base_path(base: &str) -> Result<(), String> {
    if base.is_empty() {
        return Ok(());
    }
    let ok = base.strip_prefix('/').is_some_and(|rest| {
        rest.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
        })
    });
    if ok {
        Ok(())
    } else {
        Err(format!(
            "base_path `{base}`: use an empty value or a path like `/kervan` (lowercase letters, digits, `-`, `_`, `.`; no `/` at the end)"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::check_base_path;

    #[test]
    fn base_path_values() {
        for good in ["", "/kervan", "/a/b-c", "/v1.2"] {
            assert!(check_base_path(good).is_ok(), "{good}");
        }
        for bad in ["kervan", "/kervan/", "/", "//x", "/a//b", "/Kervan", "/a b", "/../x", "/x\"\">", "https://x"] {
            assert!(check_base_path(bad).is_err(), "{bad}");
        }
    }
}
