//! The values templates see. Templates only read these; they never compute paths.

use serde::Serialize;

use crate::content::{Content, Page};
use crate::site::SiteConfig;

#[derive(Debug, Clone, Serialize)]
pub struct SiteView {
    pub title: String,
    pub description: String,
    pub version: String,
    pub github: String,
    /// The site's `base_path`: empty, or `/kervan`. Templates put it before every site path:
    /// `{{ site.base }}/assets/css/base.css`.
    pub base: String,
    /// Header links, already resolved to URLs.
    pub nav: Vec<LinkView>,
    /// The first page of the docs.
    pub docs_url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkView {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct NavSection {
    pub title: String,
    pub pages: Vec<NavPage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NavPage {
    pub title: String,
    pub url: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TocEntry {
    pub level: u8,
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageView {
    pub title: String,
    pub description: String,
    pub url: String,
    /// The Markdown copy of the page.
    pub md_url: String,
    /// The source file inside `website/content`, for the "Edit this page" link.
    pub source: String,
    pub section: String,
    pub html: String,
    pub toc: Vec<TocEntry>,
    pub prev: Option<LinkView>,
    pub next: Option<LinkView>,
}

/// What `home.html` and `404.html` get.
#[derive(Debug, Clone, Serialize)]
pub struct SiteOnly<'a> {
    pub site: &'a SiteView,
    pub nav: Vec<NavSection>,
}

/// What `page.html` gets.
#[derive(Debug, Clone, Serialize)]
pub struct PageContext<'a> {
    pub site: &'a SiteView,
    pub nav: Vec<NavSection>,
    pub page: PageView,
}

pub fn site_view(config: &SiteConfig, nav: Vec<LinkView>, docs_url: String) -> SiteView {
    SiteView {
        title: config.title.clone(),
        description: config.description.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        github: config.github.clone(),
        base: config.base_path.clone(),
        nav,
        docs_url,
    }
}

/// The side menu, with `active` set on the current page.
pub fn nav(content: &Content, current: Option<usize>) -> Vec<NavSection> {
    content
        .sections
        .iter()
        .filter(|section| !section.pages.is_empty())
        .map(|section| NavSection {
            title: section.title.clone(),
            pages: section
                .pages
                .iter()
                .map(|&index| NavPage {
                    title: content.pages[index].title.clone(),
                    url: content.pages[index].url.clone(),
                    active: Some(index) == current,
                })
                .collect(),
        })
        .collect()
}

/// `## ` and `### ` headings, for "On this page".
pub fn toc(page: &Page) -> Vec<TocEntry> {
    page.headings
        .iter()
        .filter(|heading| heading.level == 2 || heading.level == 3)
        .map(|heading| TocEntry { level: heading.level, id: heading.id.clone(), text: heading.text.clone() })
        .collect()
}

pub fn link_to(page: &Page) -> LinkView {
    LinkView { label: page.title.clone(), url: page.url.clone() }
}
