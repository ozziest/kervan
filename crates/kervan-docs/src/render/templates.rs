//! Loading the theme's templates.

use std::path::{Path, PathBuf};

use minijinja::value::Serde;
use minijinja::{Environment, UndefinedBehavior, Value};
use serde::Serialize;

use crate::error::{BuildError, BuildErrors};
use crate::paths::Paths;

pub struct Templates {
    env: Environment<'static>,
    dir: PathBuf,
}

impl Templates {
    /// Loads every `.html` file under `theme/templates`. A syntax error stops the build.
    pub fn load(paths: &Paths, errors: &mut BuildErrors) -> Self {
        let dir = paths.theme.join("templates");
        let mut env = Environment::new();
        // A typo like `{{ page.tilte }}` is an error, not an empty string.
        env.set_undefined_behavior(UndefinedBehavior::Strict);
        let mut files = Vec::new();
        collect_files(&dir, &mut files);
        if files.is_empty() {
            errors.push(BuildError::new(paths.display(&dir), "there are no templates"));
        }
        for file in files {
            let name = template_name(&dir, &file);
            let shown = paths.display(&file).to_path_buf();
            match std::fs::read_to_string(&file) {
                Ok(source) => {
                    if let Err(e) = env.add_template_owned(name, source) {
                        errors.push(BuildError::new(&shown, format!("template error: {e:#}")));
                    }
                }
                Err(e) => errors.push(BuildError::new(&shown, format!("cannot read the template: {e}"))),
            }
        }
        Self { env, dir: paths.display(&dir).to_path_buf() }
    }

    pub fn render<T: Serialize>(&self, name: &str, context: &T) -> Result<String, BuildError> {
        let shown = self.dir.join(name);
        let template = self
            .env
            .get_template(name)
            .map_err(|e| BuildError::new(&shown, format!("{e:#}")))?;
        template
            .render(Value::from(Serde(context)))
            .map_err(|e| BuildError::new(&shown, format!("{e:#}")))
    }
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "html") {
            files.push(path);
        }
    }
}

/// `theme/templates/partials/header.html` → `partials/header.html`.
fn template_name(dir: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(dir).unwrap_or(file);
    rel.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
