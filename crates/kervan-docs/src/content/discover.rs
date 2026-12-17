//! Finding sections and pages on disk.
//!
//! `website/content/03-business-logic/01-hooks-and-events.md` is page "hooks-and-events" of
//! section "business-logic". The number prefixes set the menu order and never show in URLs.

use std::path::{Path, PathBuf};

use crate::error::{BuildError, BuildErrors};
use crate::paths::Paths;

pub struct FoundSection {
    pub slug: String,
    pub title: String,
    pub files: Vec<FoundFile>,
}

pub struct FoundFile {
    pub path: PathBuf,
    pub rel: String,
    pub slug: String,
}

pub fn discover(paths: &Paths, errors: &mut BuildErrors) -> Vec<FoundSection> {
    let mut sections = Vec::new();
    for (_, slug, path) in ordered_entries(&paths.content, paths, errors) {
        if !path.is_dir() {
            errors.push(BuildError::new(paths.display(&path), "only section folders belong in `website/content`"));
            continue;
        }
        let dir_name = file_name(&path);
        let mut files = Vec::new();
        for (_, page_slug, file) in ordered_entries(&path, paths, errors) {
            let Some(stem) = page_slug.strip_suffix(".md") else {
                errors.push(BuildError::new(paths.display(&file), "only `.md` pages belong in a section folder"));
                continue;
            };
            files.push(FoundFile {
                rel: format!("{dir_name}/{}", file_name(&file)),
                slug: stem.to_string(),
                path: file,
            });
        }
        sections.push(FoundSection { title: title_of(&slug), slug, files });
    }
    sections
}

/// The entries of a folder that carry an `NN-` prefix, sorted by it. Hidden files are skipped.
fn ordered_entries(dir: &Path, paths: &Paths, errors: &mut BuildErrors) -> Vec<(u32, String, PathBuf)> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            errors.push(BuildError::new(paths.display(dir), format!("cannot read the folder: {e}")));
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = file_name(&path);
        if name.starts_with('.') {
            continue;
        }
        match split_order(&name) {
            Some((order, slug)) => found.push((order, slug.to_string(), path)),
            None => errors.push(BuildError::new(
                paths.display(&path),
                "the name must start with a number and a dash, like `01-introduction.md`, and use only a-z, 0-9 and `-`",
            )),
        }
    }
    found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    found
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `"01-getting-started"` → `(1, "getting-started")`. `.md` is allowed at the end.
pub fn split_order(name: &str) -> Option<(u32, &str)> {
    let (number, rest) = name.split_once('-')?;
    let order = number.parse::<u32>().ok()?;
    let slug = rest.strip_suffix(".md").unwrap_or(rest);
    let valid = !slug.is_empty()
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    valid.then_some((order, rest))
}

/// Words a section title writes in capitals: a slug is lowercase, so `api` would read as `Api`.
const ACRONYMS: [&str; 4] = ["api", "http", "sql", "ui"];

/// `"getting-started"` → `"Getting started"`; `"api-and-clients"` → `"API and clients"`.
pub fn title_of(slug: &str) -> String {
    let words = slug
        .split('-')
        .map(|word| if ACRONYMS.contains(&word) { word.to_ascii_uppercase() } else { word.to_string() })
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_the_order_prefix() {
        assert_eq!(split_order("01-getting-started"), Some((1, "getting-started")));
        assert_eq!(split_order("12-hooks-and-events.md"), Some((12, "hooks-and-events.md")));
        assert_eq!(split_order("getting-started"), None);
        assert_eq!(split_order("01-Getting_Started"), None);
        assert_eq!(split_order("01-"), None);
    }

    #[test]
    fn makes_a_title_from_a_slug() {
        assert_eq!(title_of("getting-started"), "Getting started");
        assert_eq!(title_of("data"), "Data");
        assert_eq!(title_of("api-and-clients"), "API and clients");
        assert_eq!(title_of("rapid-ui"), "Rapid UI");
    }
}
