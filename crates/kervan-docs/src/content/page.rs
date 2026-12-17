//! What the first pass knows about the site.

use std::path::PathBuf;

/// A heading inside a page. `id` is the same id the HTML renderer writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub id: String,
    /// The 1-based source line.
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct Page {
    /// The Markdown file on disk.
    pub file: PathBuf,
    /// The same file as error messages show it.
    pub shown: PathBuf,
    /// The path inside `website/content`, with `/` separators: `03-business-logic/01-hooks-and-events.md`.
    pub rel: String,
    /// Index into [`Content::sections`].
    pub section: usize,
    pub slug: String,
    /// The page's path inside the site: `/docs/business-logic/hooks-and-events/`. The output
    /// folder comes from it.
    pub path: String,
    /// The URL links use: [`Page::path`] after the site's `base_path`.
    pub url: String,
    pub title: String,
    pub description: String,
    /// The Markdown source, front matter included.
    pub text: String,
    pub headings: Vec<Heading>,
}

impl Page {
    pub fn has_anchor(&self, id: &str) -> bool {
        self.headings.iter().any(|heading| heading.id == id)
    }
}

#[derive(Debug, Clone)]
pub struct Section {
    pub slug: String,
    pub title: String,
    /// Indexes into [`Content::pages`], in menu order.
    pub pages: Vec<usize>,
}

/// Every section and page, in menu order.
#[derive(Debug, Clone, Default)]
pub struct Content {
    pub sections: Vec<Section>,
    pub pages: Vec<Page>,
}

impl Content {
    pub fn page_by_rel(&self, rel: &str) -> Option<&Page> {
        self.pages.iter().find(|page| page.rel == rel)
    }

    /// Pages in reading order: the menu order, top to bottom.
    pub fn reading_order(&self) -> Vec<usize> {
        self.sections
            .iter()
            .flat_map(|section| section.pages.iter().copied())
            .collect()
    }
}
