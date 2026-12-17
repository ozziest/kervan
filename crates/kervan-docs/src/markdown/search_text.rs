//! The text the search box looks through: one entry per `##`/`###` section of a page.

use comrak::nodes::{AstNode, NodeValue};

use crate::content::Heading;

/// How much text one search entry keeps.
const MAX_CHARS: usize = 360;

#[derive(Debug, Default)]
pub struct SearchSection {
    /// `(id, text)` of the heading the section starts with; `None` for the text before it.
    pub heading: Option<(String, String)>,
    pub text: String,
}

pub fn sections<'a>(root: &'a AstNode<'a>, headings: &[Heading]) -> Vec<SearchSection> {
    let mut sections = vec![SearchSection::default()];
    for node in root.children() {
        let (is_heading, skip, line) = {
            let data = node.data();
            let is_heading = matches!(&data.value, NodeValue::Heading(h) if h.level <= 3);
            let skip = matches!(&data.value, NodeValue::FrontMatter(_) | NodeValue::CodeBlock(_));
            (is_heading, skip, data.sourcepos.start.line)
        };
        if is_heading {
            let heading = headings.iter().find(|heading| heading.line == line);
            sections.push(SearchSection {
                heading: heading.map(|heading| (heading.id.clone(), heading.text.clone())),
                text: String::new(),
            });
        } else if !skip && let Some(current) = sections.last_mut() {
            current.text.push_str(&node.collect_text());
            current.text.push(' ');
        }
    }
    for section in &mut sections {
        section.text = shorten(&section.text);
    }
    sections.retain(|section| section.heading.is_some() || !section.text.is_empty());
    sections
}

fn shorten(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let joined = words.join(" ");
    if joined.chars().count() <= MAX_CHARS {
        return joined;
    }
    let cut: String = joined.chars().take(MAX_CHARS).collect();
    match cut.rsplit_once(' ') {
        Some((head, _)) => format!("{head}…"),
        None => format!("{cut}…"),
    }
}
