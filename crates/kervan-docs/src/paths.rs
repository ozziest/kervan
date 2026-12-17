//! Where the site's inputs and output live.

use std::path::{Path, PathBuf};

/// The folders and files the build reads and writes.
#[derive(Debug, Clone)]
pub struct Paths {
    /// The repository root. Error messages show paths relative to it.
    pub root: PathBuf,
    /// `website/site.toml`: the site settings.
    pub site_config: PathBuf,
    /// `website/content`: one folder per section, one Markdown file per page.
    pub content: PathBuf,
    /// `website/theme`: templates and assets.
    pub theme: PathBuf,
    /// `golden`: code samples are read from here.
    pub golden: PathBuf,
    /// `LLM.md`: copied to the site as-is.
    pub llm_md: PathBuf,
    /// `llm/`: the topic files of the guide `LLM.md` links to, copied to the site as-is.
    pub llm_dir: PathBuf,
    /// Where the site is written.
    pub dist: PathBuf,
}

impl Paths {
    /// The standard layout under a repository root.
    pub fn from_root(root: &Path) -> Self {
        let website = root.join("website");
        Self {
            root: root.to_path_buf(),
            site_config: website.join("site.toml"),
            content: website.join("content"),
            theme: website.join("theme"),
            golden: root.join("golden"),
            llm_md: root.join("LLM.md"),
            llm_dir: root.join("llm"),
            dist: website.join("dist"),
        }
    }

    /// The repository this crate is built from (`crates/kervan-docs/../..`).
    pub fn of_this_repository() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let root = root.canonicalize().unwrap_or(root);
        Self::from_root(&root)
    }

    /// A path shown in messages: relative to the repository root when it is inside it.
    pub fn display<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.root).unwrap_or(path)
    }
}
