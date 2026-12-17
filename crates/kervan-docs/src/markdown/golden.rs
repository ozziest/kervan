//! Code samples read from the golden project, so they never drift from code that compiles.
//!
//! In golden source, a region is marked with two comment lines:
//!
//! ```text
//! // docs:start normalize_email
//! pub async fn normalize_email(..) { .. }
//! // docs:end normalize_email
//! ```
//!
//! A page asks for it with an empty fenced block: ```` ```rust golden=src/tables/users.rs#normalize_email ````.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// Reads golden files once and hands out regions.
pub struct GoldenSource {
    dir: PathBuf,
    files: HashMap<String, Result<String, String>>,
}

/// A region ready to show: the path to print above it and its code.
pub struct Region {
    pub shown_path: String,
    pub code: String,
}

impl GoldenSource {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), files: HashMap::new() }
    }

    /// `spec` is `path/inside/golden.rs#region`.
    pub fn region(&mut self, spec: &str) -> Result<Region, String> {
        let (file, name) = spec
            .split_once('#')
            .ok_or_else(|| format!("`golden={spec}` needs a region: `golden=path.rs#name`"))?;
        check_relative(file)?;
        let dir = &self.dir;
        let source = self
            .files
            .entry(file.to_string())
            .or_insert_with(|| {
                std::fs::read_to_string(dir.join(file)).map_err(|e| format!("cannot read `golden/{file}`: {e}"))
            })
            .clone()?;
        let code = extract_region(&source, name).map_err(|e| format!("`golden/{file}`: {e}"))?;
        Ok(Region { shown_path: format!("golden/{file}"), code })
    }
}

/// Only plain relative paths: no `..`, no absolute paths. A page cannot read outside `golden/`.
fn check_relative(file: &str) -> Result<(), String> {
    let path = Path::new(file);
    let plain = !file.is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if plain { Ok(()) } else { Err(format!("`{file}` must be a plain path inside `golden/`")) }
}

/// The lines between `// docs:start name` and `// docs:end name`, without marker lines and
/// without the indentation they share.
pub fn extract_region(source: &str, name: &str) -> Result<String, String> {
    let start = format!("// docs:start {name}");
    let end = format!("// docs:end {name}");
    if !source.lines().any(|line| line.trim() == start) {
        return Err(format!("there is no `{start}` line"));
    }

    let mut lines = source
        .lines()
        .map(str::trim_end)
        .skip_while(|line| line.trim() != start)
        .skip(1);
    let mut body = Vec::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim() == end {
            closed = true;
            break;
        }
        if line.trim() == start {
            return Err(format!("the region `{name}` starts twice"));
        }
        if !line.trim_start().starts_with("// docs:") {
            body.push(line);
        }
    }
    if !closed {
        return Err(format!("the region `{name}` has no `{end}` line"));
    }
    if lines.any(|line| line.trim() == start) {
        return Err(format!("the region `{name}` is defined twice"));
    }

    while body.first().is_some_and(|line| line.trim().is_empty()) {
        body.remove(0);
    }
    while body.last().is_some_and(|line| line.trim().is_empty()) {
        body.pop();
    }
    if body.is_empty() {
        return Err(format!("the region `{name}` is empty"));
    }
    let indent = body
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut code = String::new();
    for line in body {
        code.push_str(line.get(indent..).unwrap_or("").trim_end());
        code.push('\n');
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "use x;\n\n    // docs:start a\n    fn a() {\n        // docs:start b\n        b();\n        // docs:end b\n    }\n    // docs:end a\n";

    #[test]
    fn extracts_and_dedents_a_region() {
        assert_eq!(extract_region(SOURCE, "a").unwrap(), "fn a() {\n    b();\n}\n");
        assert_eq!(extract_region(SOURCE, "b").unwrap(), "b();\n");
    }

    #[test]
    fn reports_missing_and_broken_regions() {
        assert!(
            extract_region(SOURCE, "c")
                .unwrap_err()
                .contains("no `// docs:start c`")
        );
        assert!(
            extract_region("// docs:start a\nx\n", "a")
                .unwrap_err()
                .contains("no `// docs:end a`")
        );
        assert!(
            extract_region("// docs:start a\n// docs:end a\n", "a")
                .unwrap_err()
                .contains("empty")
        );
    }

    #[test]
    fn refuses_paths_outside_golden() {
        assert!(check_relative("src/v1/users.rs").is_ok());
        assert!(check_relative("../Cargo.toml").is_err());
        assert!(check_relative("/etc/passwd").is_err());
        assert!(check_relative("").is_err());
    }
}
