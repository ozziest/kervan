//! Code blocks: the info string, syntax highlighting and the HTML around them.
//!
//! Highlighting happens at build time and writes CSS classes (`s-keyword`, `s-string`, ..),
//! so the theme's CSS decides the colors and the page needs no JavaScript for it.

use syntect::html::{ClassStyle, ClassedHTMLGenerator};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

use super::escape_html;

/// What a fenced block's info string asks for: ```` ```rust golden=src/tables/users.rs#users_resource ````.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CodeInfo {
    pub lang: String,
    /// `path#region` inside `golden/`.
    pub golden: Option<String>,
    /// A file name or label shown above the code.
    pub title: Option<String>,
}

pub fn parse_info(info: &str) -> Result<CodeInfo, String> {
    let mut words = info.split_whitespace();
    let mut parsed = CodeInfo { lang: words.next().unwrap_or("").to_string(), ..CodeInfo::default() };
    for word in words {
        match word.split_once('=') {
            Some(("golden", value)) if !value.is_empty() => parsed.golden = Some(value.to_string()),
            Some(("title", value)) if !value.is_empty() => parsed.title = Some(value.to_string()),
            _ => return Err(format!("unknown code block option `{word}`; use `golden=path#region` or `title=name`")),
        }
    }
    Ok(parsed)
}

pub struct Highlighter {
    syntaxes: SyntaxSet,
}

impl Default for Highlighter {
    fn default() -> Self {
        Self { syntaxes: SyntaxSet::load_defaults_newlines() }
    }
}

impl Highlighter {
    /// The full HTML of a code block: a header with the file name and a copy button, then the code.
    pub fn figure(&self, lang: &str, title: Option<&str>, from_golden: bool, code: &str) -> String {
        let mut html = String::from("<figure class=\"code\">\n<figcaption class=\"code-head\">");
        match title {
            Some(title) => html.push_str(&format!("<span class=\"code-file\">{}</span>", escape_html(title))),
            None => html.push_str(&format!("<span class=\"code-lang\">{}</span>", escape_html(label(lang)))),
        }
        if from_golden {
            html.push_str("<span class=\"badge\">From golden</span>");
        }
        html.push_str(concat!(
            "<button type=\"button\" class=\"code-copy\" aria-label=\"Copy code\" data-copy-code>",
            "<svg width=\"14\" height=\"14\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" ",
            "stroke-width=\"2\" aria-hidden=\"true\"><rect x=\"9\" y=\"9\" width=\"12\" height=\"12\" rx=\"2\"></rect>",
            "<path d=\"M5 15V5a2 2 0 0 1 2-2h10\"></path></svg></button></figcaption>\n",
        ));
        html.push_str(&format!("<pre class=\"code-body\"><code class=\"language-{}\">", escape_html(lang)));
        html.push_str(&self.highlight(lang, code));
        html.push_str("</code></pre>\n</figure>\n");
        html
    }

    fn highlight(&self, lang: &str, code: &str) -> String {
        let token = match lang {
            "shell" | "console" | "sh" | "zsh" => "bash",
            "ts" | "typescript" => "js", // the bundled syntaxes have JavaScript, not TypeScript
            other => other,
        };
        let Some(syntax) = self.syntaxes.find_syntax_by_token(token) else {
            return escape_html(code);
        };
        let mut generator = ClassedHTMLGenerator::new_with_class_style(
            syntax,
            &self.syntaxes,
            ClassStyle::SpacedPrefixed { prefix: "s-" },
        );
        for line in LinesWithEndings::from(code) {
            if generator
                .parse_html_for_line_which_includes_newline(line)
                .is_err()
            {
                return escape_html(code);
            }
        }
        generator.finalize()
    }
}

fn label(lang: &str) -> &str {
    match lang {
        "" | "text" => "text",
        "sh" | "bash" | "shell" | "zsh" | "console" => "terminal",
        "ts" => "typescript",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_info_string() {
        let info = parse_info("rust golden=src/tables/users.rs#users_resource").unwrap();
        assert_eq!(info.lang, "rust");
        assert_eq!(info.golden.as_deref(), Some("src/tables/users.rs#users_resource"));
        assert!(parse_info("rust golen=x").is_err());
        assert_eq!(parse_info("").unwrap(), CodeInfo::default());
    }

    #[test]
    fn highlights_rust_with_classes_and_escapes_html() {
        let html = Highlighter::default().figure("rust", Some("a<b>.rs"), true, "pub fn a() -> Vec<u8> {}\n");
        assert!(html.contains("s-storage") || html.contains("s-keyword"), "{html}");
        assert!(html.contains("a&lt;b&gt;.rs"));
        assert!(!html.contains("<u8>"), "{html}");
        assert!(html.contains("From golden"));
    }

    #[test]
    fn highlights_typescript_as_javascript() {
        let html = Highlighter::default().figure("ts", None, false, "const page = await api.resource(\"posts\");\n");
        assert!(html.contains("s-storage") || html.contains("s-keyword"), "{html}");
        assert!(html.contains(">typescript<"), "{html}");
    }
}
