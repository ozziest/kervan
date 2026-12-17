//! Heading ids, computed exactly the way comrak's HTML renderer computes them.

use comrak::Anchorizer;
use comrak::nodes::{AstNode, NodeValue};

use crate::content::Heading;

/// Every heading in document order. The renderer gives ids to headings in the same order
/// with the same algorithm, so these ids are the ids in the HTML.
pub fn collect<'a>(root: &'a AstNode<'a>) -> Vec<Heading> {
    let mut anchorizer = Anchorizer::new();
    let mut headings = Vec::new();
    for node in root.descendants() {
        let (level, line) = match &node.data().value {
            NodeValue::Heading(heading) => (heading.level, node.data().sourcepos.start.line),
            _ => continue,
        };
        let text = node.collect_text();
        let id = anchorizer.anchorize(&text);
        headings.push(Heading { level, text, id, line });
    }
    headings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_match_the_rendered_html() {
        let md = "## What a hook returns\n\n### `Record`\n\n## What a hook returns\n";
        let arena = comrak::Arena::new();
        let options = crate::markdown::options();
        let root = comrak::parse_document(&arena, md, &options);
        let headings = collect(root);
        let mut html = String::new();
        comrak::format_html(root, &options, &mut html).unwrap();
        for heading in &headings {
            assert!(html.contains(&format!("id=\"{}\"", heading.id)), "{} not in {html}", heading.id);
        }
        let ids: Vec<_> = headings.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["what-a-hook-returns", "record", "what-a-hook-returns-1"]);
    }
}
