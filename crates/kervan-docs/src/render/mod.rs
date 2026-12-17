//! Building the whole site.

mod context;
mod output;
mod page;
mod search_index;
mod templates;

use crate::content::{self, Content};
use crate::error::{BuildError, BuildErrors};
use crate::markdown::code::Highlighter;
use crate::markdown::golden::GoldenSource;
use crate::paths::Paths;
use crate::site::SiteConfig;

use context::{LinkView, PageContext, PageView, SiteOnly, SiteView};
use output::Output;
use templates::Templates;

/// What a successful build wrote.
#[derive(Debug)]
pub struct BuildReport {
    pub pages: usize,
    pub files: usize,
    /// The site's `base_path`, for the preview server.
    pub base_path: String,
}

/// Reads `website/`, checks everything, and replaces `website/dist`.
/// Nothing is written unless the whole site built without a single problem.
pub fn build(paths: &Paths) -> Result<BuildReport, BuildErrors> {
    let mut errors = BuildErrors::default();
    let config = SiteConfig::load(&paths.site_config, paths.display(&paths.site_config))
        .map_err(|e| errors.push(e))
        .ok();
    // Pages with problems are left out, and the rest are still checked, so one run reports
    // every problem. Nothing is written while any problem is left.
    // With broken settings the pages are still checked (as if served from the root), so one run
    // reports every problem.
    let base_path = config
        .as_ref()
        .map(|config| config.base_path.as_str())
        .unwrap_or("");
    let content = content::load(paths, base_path, &mut errors);
    let templates = Templates::load(paths, &mut errors);
    let Some(config) = config else {
        return Err(errors);
    };

    let site = resolve_site(&config, &content, paths, &mut errors);
    let mut output = Output::default();
    render_pages(&content, &site, &templates, paths, &mut output, &mut errors);
    render_fixed(&content, &site, &templates, &mut output, &mut errors);
    add_static(paths, &mut output, &mut errors);
    if !errors.is_empty() {
        return Err(errors);
    }

    output.write(&paths.dist, paths)?;
    Ok(BuildReport { pages: content.pages.len(), files: output.file_count(), base_path: config.base_path })
}

/// Header links: a content file becomes its page URL; a site path must be a page the build writes.
fn resolve_site(config: &SiteConfig, content: &Content, paths: &Paths, errors: &mut BuildErrors) -> SiteView {
    let shown = paths.display(&paths.site_config);
    let mut nav = Vec::new();
    for link in &config.nav {
        let url = if link.href.ends_with(".md") && !link.href.starts_with('/') {
            content.page_by_rel(&link.href).map(|page| page.url.clone())
        } else if link.href == "/" || link.href == "/LLM.md" {
            Some(format!("{}{}", config.base_path, link.href))
        } else {
            None
        };
        match url {
            Some(url) => nav.push(LinkView { label: link.label.clone(), url }),
            None => errors
                .push(BuildError::new(shown, format!("nav link `{}`: there is no page `{}`", link.label, link.href))),
        }
    }
    let docs_url = content
        .reading_order()
        .first()
        .map(|&index| content.pages[index].url.clone())
        .unwrap_or_default();
    context::site_view(config, nav, docs_url)
}

fn render_pages(
    content: &Content,
    site: &SiteView,
    templates: &Templates,
    paths: &Paths,
    output: &mut Output,
    errors: &mut BuildErrors,
) {
    let mut golden = GoldenSource::new(&paths.golden);
    let highlighter = Highlighter::default();
    let assets = paths.theme.join("assets");
    let order = content.reading_order();
    let mut search = Vec::new();

    for (position, &index) in order.iter().enumerate() {
        let page = &content.pages[index];
        let Some(rendered) = page::render(page, content, &mut golden, &highlighter, &assets, errors) else { continue };
        let section = content.sections[page.section].title.clone();
        search.extend(search_index::entries(page, &section, &rendered.search));

        let view = PageView {
            title: page.title.clone(),
            description: page.description.clone(),
            url: page.url.clone(),
            md_url: format!("{}index.md", page.url),
            source: page.rel.clone(),
            section,
            html: rendered.html,
            toc: context::toc(page),
            prev: position
                .checked_sub(1)
                .map(|p| context::link_to(&content.pages[order[p]])),
            next: order
                .get(position + 1)
                .map(|&n| context::link_to(&content.pages[n])),
        };
        let page_context = PageContext { site, nav: context::nav(content, Some(index)), page: view };
        match templates.render("page.html", &page_context) {
            Ok(html) => {
                let dir = page.path.trim_matches('/');
                output.add(format!("{dir}/index.html"), html);
                output.add(format!("{dir}/index.md"), rendered.markdown);
            }
            Err(e) => errors.push(e),
        }
    }

    match serde_json::to_vec(&search) {
        Ok(json) => output.add("search-index.json", json),
        Err(e) => {
            errors.push(BuildError::new(paths.display(&paths.dist), format!("cannot write the search index: {e}")))
        }
    }
}

/// The home page and the 404 page.
fn render_fixed(
    content: &Content,
    site: &SiteView,
    templates: &Templates,
    output: &mut Output,
    errors: &mut BuildErrors,
) {
    let context = SiteOnly { site, nav: context::nav(content, None) };
    for (template, target) in [("home.html", "index.html"), ("404.html", "404.html")] {
        match templates.render(template, &context) {
            Ok(html) => output.add(target, html),
            Err(e) => errors.push(e),
        }
    }
}

/// Theme assets, `LLM.md` and its topic files (`llm/`, linked from `LLM.md` as `llm/<file>.md`).
fn add_static(paths: &Paths, output: &mut Output, errors: &mut BuildErrors) {
    if let Err(e) = output.add_dir(&paths.theme.join("assets"), "assets", paths) {
        errors.push(e);
    }
    match std::fs::read(&paths.llm_md) {
        Ok(bytes) => output.add("LLM.md", bytes),
        Err(e) => errors.push(BuildError::new(paths.display(&paths.llm_md), format!("cannot read LLM.md: {e}"))),
    }
    if paths.llm_dir.is_dir()
        && let Err(e) = output.add_dir(&paths.llm_dir, "llm", paths)
    {
        errors.push(e);
    }
}
