//! The real website builds, and a broken one reports every problem at once.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use kervan_docs::{Paths, build};

/// A fresh folder under the system temp dir; its `dist` subfolder is the build output.
fn temp_dir(name: &str) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("kervan-docs-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn the_real_website_builds() {
    let out = temp_dir("real");
    let mut paths = Paths::of_this_repository();
    paths.dist = out.join("dist");

    let report = build(&paths).unwrap_or_else(|errors| panic!("{errors}"));

    assert!(report.pages >= 4);
    let home = std::fs::read_to_string(paths.dist.join("index.html")).unwrap();
    assert!(home.contains("in code you can review"));
    let hooks = std::fs::read_to_string(
        paths
            .dist
            .join("docs/business-logic/hooks-and-events/index.html"),
    )
    .unwrap();
    assert!(hooks.contains("golden/src/tables/users.rs"), "golden code is pulled in");
    let base = &report.base_path;
    assert!(
        hooks.contains(&format!("href=\"{base}/docs/core-concepts/resources-and-endpoints/\"")),
        "links are rewritten"
    );
    assert!(!hooks.contains("style=\""), "no inline styles: the CSP forbids them");
    assert!(paths.dist.join("search-index.json").exists());
    assert!(paths.dist.join("LLM.md").exists());
    assert!(paths.dist.join("llm/resources.md").exists(), "the topic files LLM.md links to");
    assert_every_site_url_has_the_base(&paths.dist, base);
    std::fs::remove_dir_all(out).unwrap();
}

/// A small site on the real theme, built with and without a base path.
#[test]
fn every_site_url_starts_with_the_base_path() {
    for base in ["", "/kervan", "/a/b"] {
        let root = temp_dir("base");
        let real = Paths::of_this_repository();
        let mut paths = Paths::from_root(&root);
        paths.theme = real.theme.clone();
        paths.llm_md = real.llm_md.clone();
        write(
            &paths.site_config,
            &format!(
                "title = \"T\"\ndescription = \"D\"\nbase_path = \"{base}\"\n\
                 nav = [{{ label = \"Home\", href = \"/\" }}, {{ label = \"LLM\", href = \"/LLM.md\" }}]\n"
            ),
        );
        write(&paths.golden.join("src/a.rs"), "");
        write(
            &paths.content.join("01-guide/01-start.md"),
            "+++\ntitle = \"Start\"\ndescription = \"First.\"\n+++\n\n## Usage\n\nSee [next](02-next.md#more).\n",
        );
        write(
            &paths.content.join("01-guide/02-next.md"),
            "+++\ntitle = \"Next\"\ndescription = \"Second.\"\n+++\n\n## More\n\nBack to [start](01-start.md).\n",
        );

        let report = build(&paths).unwrap_or_else(|errors| panic!("{errors}"));
        assert_eq!(report.base_path, base);
        assert!(paths.dist.join("docs/guide/start/index.html").exists(), "the output folders have no base");
        let start = read_decoded(&paths.dist.join("docs/guide/start/index.html"));
        assert!(start.contains(&format!("href=\"{base}/docs/guide/next/#more\"")), "{base}: content links");
        assert!(start.contains(&format!("href=\"{base}/LLM.md\"")), "{base}: nav links");
        assert_every_site_url_has_the_base(&paths.dist, base);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn a_bad_base_path_is_a_build_error() {
    let root = temp_dir("bad-base");
    let real = Paths::of_this_repository();
    let mut paths = Paths::from_root(&root);
    paths.theme = real.theme.clone();
    paths.llm_md = real.llm_md.clone();
    write(&paths.site_config, "title = \"T\"\ndescription = \"D\"\nbase_path = \"/kervan/\"\n");
    write(&paths.content.join("01-guide/01-start.md"), "+++\ntitle = \"S\"\ndescription = \"F.\"\n+++\n\nHi.\n");

    let text = build(&paths).expect_err("the build must fail").to_string();
    assert!(text.contains("base_path `/kervan/`"), "{text}");
    assert!(!paths.dist.exists());
    std::fs::remove_dir_all(root).unwrap();
}

/// Every URL that starts with `/` in the built HTML, CSS, JS and search index starts with the
/// base path. A template that forgets `{{ site.base }}` works on a local preview at the root and
/// breaks on GitHub Pages, so this catches it here.
fn assert_every_site_url_has_the_base(dist: &Path, base: &str) {
    const OPENERS: [&str; 6] = ["href=\"", "src=\"", "url(\"", "url(", "data-search-index=\"", "data-copy-page=\""];
    let mut problems = Vec::new();
    for file in files_under(dist) {
        let name = file.to_string_lossy().to_string();
        let checked = [".html", ".css", ".js", ".json"]
            .iter()
            .any(|ext| name.ends_with(ext));
        if !checked {
            continue;
        }
        let text = read_decoded(&file);
        let mut urls: Vec<&str> = Vec::new();
        for opener in OPENERS {
            urls.extend(
                text.match_indices(opener)
                    .map(|(at, _)| &text[at + opener.len()..]),
            );
        }
        if name.ends_with("search-index.json") {
            urls.extend(
                text.match_indices("\"u\":\"")
                    .map(|(at, _)| &text[at + 5..]),
            );
        }
        for url in urls {
            let is_site_path = url.starts_with('/') && !url.starts_with("//");
            if is_site_path && !(url.starts_with(&format!("{base}/"))) {
                let shown: String = url.chars().take(60).collect();
                problems.push(format!("{}: {shown}", file.strip_prefix(dist).unwrap().display()));
            }
        }
    }
    assert!(problems.is_empty(), "URLs without the base path `{base}`:\n{}", problems.join("\n"));
}

/// The file's text with `&#x2f;` turned back into `/`: templates escape `/` in values, and
/// browsers read both the same way.
fn read_decoded(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap()
        .replace("&#x2f;", "/")
        .replace("&#x2F;", "/")
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn a_broken_site_reports_every_problem_and_writes_nothing() {
    let root = temp_dir("broken");
    let real = Paths::of_this_repository();
    let mut paths = Paths::from_root(&root);
    paths.theme = real.theme.clone();
    paths.llm_md = real.llm_md.clone();

    write(&paths.site_config, "title = \"T\"\ndescription = \"D\"\n");
    write(&paths.golden.join("src/a.rs"), "// docs:start one\nfn one() {}\n// docs:end one\n");
    write(
        &paths.content.join("01-guide/01-start.md"),
        "+++\ntitle = \"Start\"\ndescription = \"First.\"\n+++\n\n## Usage\n\n\
         [missing page](02-nope.md) and [missing anchor](02-next.md#nowhere)\n\n\
         ```rust golden=src/a.rs#two\n```\n",
    );
    write(&paths.content.join("01-guide/02-next.md"), "## No front matter\n");
    write(
        &paths.content.join("01-guide/03-title.md"),
        "+++\ntitle = \"A\"\ndescription = \"B\"\n+++\n\n# A second title\n",
    );

    let errors = build(&paths).expect_err("the build must fail");
    let text = errors.to_string();

    assert!(text.contains("there is no page `01-guide/02-nope.md`"), "{text}");
    assert!(text.contains("02-next.md#nowhere"), "{text}");
    assert!(text.contains("no `// docs:start two`"), "{text}");
    assert!(text.contains("02-next.md: the page has no front matter"), "{text}");
    assert!(text.contains("03-title.md:6: a page has no `#` heading"), "{text}");
    assert!(!paths.dist.exists(), "a failed build writes nothing");
    std::fs::remove_dir_all(root).unwrap();
}
