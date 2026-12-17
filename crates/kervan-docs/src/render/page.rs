//! The second pass over one page: checked links, golden code, highlighted HTML.

use comrak::nodes::NodeValue;
use comrak::{Arena, format_commonmark, format_html, parse_document};

use crate::content::{Content, Page};
use crate::error::{BuildError, BuildErrors};
use crate::markdown::code::{Highlighter, parse_info};
use crate::markdown::golden::GoldenSource;
use crate::markdown::images;
use crate::markdown::links::{Resolved, resolve};
use crate::markdown::search_text::{SearchSection, sections};
use crate::markdown::{self};

pub struct RenderedPage {
    /// The article body.
    pub html: String,
    /// The page as Markdown, with golden code filled in and links pointing at site URLs.
    /// "Copy as Markdown" serves this file.
    pub markdown: String,
    pub search: Vec<SearchSection>,
}

/// A code block found in the page, waiting to be replaced by its HTML.
struct PendingCode<'a> {
    node: &'a comrak::nodes::AstNode<'a>,
    lang: String,
    title: Option<String>,
    from_golden: bool,
}

pub fn render(
    page: &Page,
    content: &Content,
    golden: &mut GoldenSource,
    highlighter: &Highlighter,
    assets: &std::path::Path,
    errors: &mut BuildErrors,
) -> Option<RenderedPage> {
    let base_path = page.url.strip_suffix(page.path.as_str()).unwrap_or("");
    let arena = Arena::new();
    let options = markdown::options();
    let root = parse_document(&arena, &page.text, &options);
    let before = errors.0.len();

    let front_matter: Vec<_> = root
        .children()
        .filter(|node| matches!(node.data().value, NodeValue::FrontMatter(_)))
        .collect();
    for node in front_matter {
        node.detach();
    }

    let mut pending = Vec::new();
    for node in root.descendants().collect::<Vec<_>>() {
        let line = node.data().sourcepos.start.line;
        let alt = if matches!(node.data().value, NodeValue::Image(_)) { alt_text(node) } else { String::new() };
        let mut data = node.data_mut();
        match &mut data.value {
            NodeValue::Link(link) => match resolve(&link.url, page, content) {
                Ok(Resolved::Keep) => {}
                Ok(Resolved::Rewrite(url)) => link.url = url,
                Err(message) => errors.push(BuildError::at(&page.shown, line, message)),
            },
            NodeValue::Image(image) => match images::resolve(&image.url, &alt, assets, base_path) {
                Ok(url) => image.url = url,
                Err(message) => errors.push(BuildError::at(&page.shown, line, message)),
            },
            NodeValue::CodeBlock(block) => {
                let info = match parse_info(&block.info) {
                    Ok(info) => info,
                    Err(message) => {
                        errors.push(BuildError::at(&page.shown, line, message));
                        continue;
                    }
                };
                let mut title = info.title.clone();
                let mut from_golden = false;
                if let Some(spec) = &info.golden {
                    if !block.literal.trim().is_empty() {
                        errors.push(BuildError::at(&page.shown, line, "a `golden=` code block must be empty"));
                        continue;
                    }
                    match golden.region(spec) {
                        Ok(region) => {
                            block.literal = region.code;
                            title = Some(region.shown_path);
                            from_golden = true;
                        }
                        Err(message) => {
                            errors.push(BuildError::at(&page.shown, line, message));
                            continue;
                        }
                    }
                }
                block.info = info.lang.clone();
                pending.push(PendingCode { node, lang: info.lang, title, from_golden });
            }
            _ => {}
        }
    }
    if errors.0.len() != before {
        return None;
    }

    let search = sections(root, &page.headings);

    let mut body = String::new();
    if let Err(e) = format_commonmark(root, &options, &mut body) {
        errors.push(BuildError::new(&page.shown, format!("cannot write the Markdown copy: {e}")));
        return None;
    }
    let markdown = format!("# {}\n\n{}\n\n{body}", page.title, page.description);

    for code in pending {
        let literal = match &code.node.data().value {
            NodeValue::CodeBlock(block) => block.literal.clone(),
            _ => continue,
        };
        let html = highlighter.figure(&code.lang, code.title.as_deref(), code.from_golden, &literal);
        // `Raw` is written verbatim and can only be made by code, never parsed from content.
        code.node.data_mut().value = NodeValue::Raw(html);
    }

    let mut html = String::new();
    if let Err(e) = format_html(root, &options, &mut html) {
        errors.push(BuildError::new(&page.shown, format!("cannot write the HTML: {e}")));
        return None;
    }
    Some(RenderedPage { html, markdown, search })
}

/// The plain text inside an image's brackets: its alt text.
fn alt_text<'a>(node: &'a comrak::nodes::AstNode<'a>) -> String {
    let mut text = String::new();
    for child in node.descendants().skip(1) {
        match &child.data().value {
            NodeValue::Text(t) => text.push_str(t),
            NodeValue::Code(code) => text.push_str(&code.literal),
            _ => {}
        }
    }
    text
}
