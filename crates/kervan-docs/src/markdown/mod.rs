//! Markdown handling on top of comrak.

pub mod code;
pub mod golden;
pub mod headings;
pub mod images;
pub mod links;
pub mod search_text;

use comrak::Options;

/// The one comrak configuration every pass uses, so heading ids match between passes.
pub fn options() -> Options<'static> {
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.autolink = true;
    options.extension.alerts = true;
    options.extension.front_matter_delimiter = Some("+++".to_string());
    options.extension.header_id_prefix = Some(String::new());
    // `render.unsafe` stays off: raw HTML in content is never written to the page (and the
    // first pass rejects it). The build's own code blocks are `Raw` nodes, which only code makes.
    options
}

/// Escapes text for HTML element content and attribute values.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}
