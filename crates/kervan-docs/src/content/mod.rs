//! Reading `website/content`: which pages exist, in which order, and what they are called.
//!
//! This is the first pass of the build. It reads every page's front matter and headings,
//! so the second pass can check links between pages and their `#anchors`.

mod discover;
mod frontmatter;
mod page;

pub use page::{Content, Heading, Page, Section};

use comrak::Arena;
use comrak::nodes::NodeValue;

use crate::error::{BuildError, BuildErrors};
use crate::markdown;
use crate::paths::Paths;

/// Reads every section and page. A page with a problem is left out and the problem is pushed to
/// `errors`, so the build can still check the other pages and report everything at once.
/// `base_path` is the site's `base_path` setting; page URLs start with it.
pub fn load(paths: &Paths, base_path: &str, errors: &mut BuildErrors) -> Content {
    let found = discover::discover(paths, errors);
    let mut content = Content::default();

    for found_section in found {
        let section_index = content.sections.len();
        let mut section = Section { slug: found_section.slug, title: found_section.title, pages: Vec::new() };
        for file in found_section.files {
            let shown = paths.display(&file.path).to_path_buf();
            let text = match std::fs::read_to_string(&file.path) {
                Ok(text) => text,
                Err(e) => {
                    errors.push(BuildError::new(&shown, format!("cannot read the page: {e}")));
                    continue;
                }
            };
            let Some(mut page) = read_page(&shown, &file, &section.slug, section_index, text, errors) else {
                continue;
            };
            page.url = format!("{base_path}{}", page.path);
            section.pages.push(content.pages.len());
            content.pages.push(page);
        }
        content.sections.push(section);
    }

    if content.pages.is_empty() && errors.is_empty() {
        errors.push(BuildError::new(paths.display(&paths.content), "there are no pages"));
    }
    content
}

fn read_page(
    shown: &std::path::Path,
    file: &discover::FoundFile,
    section_slug: &str,
    section_index: usize,
    text: String,
    errors: &mut BuildErrors,
) -> Option<Page> {
    let arena = Arena::new();
    let options = markdown::options();
    let root = comrak::parse_document(&arena, &text, &options);
    let before = errors.0.len();

    let mut front = None;
    for node in root.descendants() {
        let data = node.data();
        let line = data.sourcepos.start.line;
        match &data.value {
            NodeValue::FrontMatter(raw) => match frontmatter::parse(raw) {
                Ok(parsed) => front = Some(parsed),
                Err(message) => errors.push(BuildError::at(shown, line, message)),
            },
            NodeValue::Heading(heading) if heading.level == 1 => errors.push(BuildError::at(
                shown,
                line,
                "a page has no `#` heading: its title comes from the front matter; start sections with `##`",
            )),
            NodeValue::HtmlBlock(_) | NodeValue::HtmlInline(_) => {
                errors.push(BuildError::at(shown, line, "raw HTML is not allowed in content; use Markdown"))
            }
            _ => {}
        }
    }

    let Some(front) = front else {
        if errors.0.len() == before {
            errors.push(BuildError::new(
                shown,
                "the page has no front matter (`+++` block with `title` and `description`)",
            ));
        }
        return None;
    };
    if errors.0.len() != before {
        return None;
    }

    let headings = markdown::headings::collect(root);
    Some(Page {
        file: file.path.clone(),
        shown: shown.to_path_buf(),
        rel: file.rel.clone(),
        section: section_index,
        path: format!("/docs/{section_slug}/{}/", file.slug),
        url: String::new(),
        slug: file.slug.clone(),
        title: front.title,
        description: front.description,
        text,
        headings,
    })
}
