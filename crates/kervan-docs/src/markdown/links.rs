//! Links between pages. Content links to other pages by their Markdown file, the way it
//! works on GitHub too: `[Hooks](../03-business-logic/01-hooks-and-events.md#signatures)`.
//! The build checks that the page and the `#anchor` exist and rewrites the link to the URL.

use crate::content::{Content, Page};

/// What to do with a link's URL.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    /// Leave it as it is (a link to another website).
    Keep,
    /// Replace it with this site URL.
    Rewrite(String),
}

pub fn resolve(url: &str, current: &Page, content: &Content) -> Result<Resolved, String> {
    if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:") {
        return Ok(Resolved::Keep);
    }
    if let Some(anchor) = url.strip_prefix('#') {
        return if current.has_anchor(anchor) {
            Ok(Resolved::Keep)
        } else {
            Err(format!("there is no heading `#{anchor}` on this page"))
        };
    }
    if url.starts_with('/') || url.contains("://") {
        return Err(format!("`{url}`: link to another page by its `.md` file, like `../02-data/01-schema.md`"));
    }

    let (path, anchor) = match url.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (url, None),
    };
    if !path.ends_with(".md") {
        return Err(format!("`{url}`: link to another page by its `.md` file"));
    }
    let base = current
        .rel
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or("");
    let rel = join(base, path).ok_or_else(|| format!("`{url}` points outside `website/content`"))?;
    let target = content
        .page_by_rel(&rel)
        .ok_or_else(|| format!("`{url}`: there is no page `{rel}`"))?;
    match anchor {
        None => Ok(Resolved::Rewrite(target.url.clone())),
        Some(anchor) if target.has_anchor(anchor) => Ok(Resolved::Rewrite(format!("{}#{anchor}", target.url))),
        Some(anchor) => Err(format!("`{url}`: the page `{rel}` has no heading `#{anchor}`")),
    }
}

/// Joins a relative path to a folder inside the content root. `None` when it leaves the root.
fn join(base: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{Heading, Section};

    fn page(rel: &str, url: &str, anchors: &[&str]) -> Page {
        Page {
            file: rel.into(),
            shown: rel.into(),
            rel: rel.into(),
            section: 0,
            slug: String::new(),
            path: url.into(),
            url: url.into(),
            title: String::new(),
            description: String::new(),
            text: String::new(),
            headings: anchors
                .iter()
                .map(|id| Heading { level: 2, text: String::new(), id: id.to_string(), line: 1 })
                .collect(),
        }
    }

    fn content() -> Content {
        Content {
            sections: vec![Section { slug: "a".into(), title: "A".into(), pages: vec![0, 1] }],
            pages: vec![
                page("01-a/01-one.md", "/docs/a/one/", &["intro"]),
                page("02-b/01-two.md", "/docs/b/two/", &["usage"]),
            ],
        }
    }

    #[test]
    fn rewrites_links_to_pages_and_anchors() {
        let content = content();
        let current = &content.pages[0];
        assert_eq!(resolve("../02-b/01-two.md", current, &content), Ok(Resolved::Rewrite("/docs/b/two/".into())));
        assert_eq!(
            resolve("../02-b/01-two.md#usage", current, &content),
            Ok(Resolved::Rewrite("/docs/b/two/#usage".into()))
        );
        assert_eq!(resolve("#intro", current, &content), Ok(Resolved::Keep));
        assert_eq!(resolve("https://crates.io", current, &content), Ok(Resolved::Keep));
    }

    #[test]
    fn reports_broken_links() {
        let content = content();
        let current = &content.pages[0];
        assert!(resolve("../02-b/01-three.md", current, &content).is_err());
        assert!(resolve("../02-b/01-two.md#missing", current, &content).is_err());
        assert!(resolve("#missing", current, &content).is_err());
        assert!(resolve("/docs/b/two/", current, &content).is_err());
        assert!(resolve("../../outside.md", current, &content).is_err());
    }
}
