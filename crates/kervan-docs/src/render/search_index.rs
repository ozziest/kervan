//! `search-index.json`: what the ⌘K search box loads the first time it opens.

use serde::Serialize;

use crate::content::Page;
use crate::markdown::search_text::SearchSection;

/// One search result. Short keys keep the file small.
#[derive(Debug, Serialize)]
pub struct Entry {
    /// Page title.
    pub t: String,
    /// Section title in the menu.
    pub s: String,
    /// URL, with `#heading` for a section entry.
    pub u: String,
    /// Heading text; empty for the page entry.
    pub h: String,
    /// Text to match and to show under the result.
    pub x: String,
}

pub fn entries(page: &Page, section_title: &str, sections: &[SearchSection]) -> Vec<Entry> {
    let mut entries = vec![Entry {
        t: page.title.clone(),
        s: section_title.to_string(),
        u: page.url.clone(),
        h: String::new(),
        x: page.description.clone(),
    }];
    for section in sections {
        let Some((id, heading)) = &section.heading else { continue };
        entries.push(Entry {
            t: page.title.clone(),
            s: section_title.to_string(),
            u: format!("{}#{id}", page.url),
            h: heading.clone(),
            x: section.text.clone(),
        });
    }
    entries
}
