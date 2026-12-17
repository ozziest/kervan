//! The finished site, kept in memory until every page rendered, then written in one go.
//! A failed build never leaves a half-written `dist` folder behind.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::BuildError;
use crate::paths::Paths;

#[derive(Default)]
pub struct Output {
    /// Path inside `dist` (with `/`) → file bytes.
    files: BTreeMap<String, Vec<u8>>,
}

impl Output {
    pub fn add(&mut self, path: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.files.insert(path.into(), bytes.into());
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Adds every file under `dir` at `prefix/<path inside dir>`.
    pub fn add_dir(&mut self, dir: &Path, prefix: &str, paths: &Paths) -> Result<(), BuildError> {
        let mut files = Vec::new();
        collect(dir, &mut files);
        for file in files {
            let rel = file.strip_prefix(dir).unwrap_or(&file);
            let rel = rel
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = std::fs::read(&file)
                .map_err(|e| BuildError::new(paths.display(&file), format!("cannot read the file: {e}")))?;
            self.add(format!("{prefix}/{rel}"), bytes);
        }
        Ok(())
    }

    /// Replaces `dist` with these files.
    pub fn write(&self, dist: &Path, paths: &Paths) -> Result<(), BuildError> {
        let shown = paths.display(dist).to_path_buf();
        // `dist` is deleted first, so refuse anything that is not clearly an output folder.
        if dist.file_name().is_none_or(|name| name != "dist") {
            return Err(BuildError::new(&shown, "the output folder must be named `dist`"));
        }
        if dist.exists() {
            std::fs::remove_dir_all(dist)
                .map_err(|e| BuildError::new(&shown, format!("cannot clear the output folder: {e}")))?;
        }
        for (rel, bytes) in &self.files {
            let target: PathBuf = rel
                .split('/')
                .fold(dist.to_path_buf(), |path, part| path.join(part));
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| BuildError::new(&shown, format!("cannot create `{}`: {e}", parent.display())))?;
            }
            std::fs::write(&target, bytes)
                .map_err(|e| BuildError::new(&shown, format!("cannot write `{rel}`: {e}")))?;
        }
        Ok(())
    }
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}
