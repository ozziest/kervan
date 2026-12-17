//! The guide for agents (`LLM.md` and `llm/*.md`) is plain files (agents read them raw), so its
//! examples cannot be pulled from golden at build time like the website's. Instead a block names
//! its source in the fence, ```` ```rust golden=src/lib.rs#app ````, holds a copy of that region,
//! and this test fails when the copy and the code differ. `KERVAN_UPDATE_LLM=1` rewrites the
//! copies from golden.
//!
//! The other tests check that every `golden/...` path the guide mentions exists, that every link
//! between its files works, and that the index in `LLM.md` names every file of `llm/`.

use std::path::{Path, PathBuf};

use kervan_docs::markdown::golden::extract_region;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `LLM.md`, then every `llm/*.md`, sorted.
fn guide_files() -> Vec<PathBuf> {
    let mut topics: Vec<PathBuf> = std::fs::read_dir(repository().join("llm"))
        .expect("llm/")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "md"))
        .collect();
    topics.sort();
    let mut files = vec![repository().join("LLM.md")];
    files.extend(topics);
    files
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// One `golden=` block: its spec, and the byte range of its body in LLM.md.
struct Block {
    spec: String,
    body: std::ops::Range<usize>,
}

fn golden_blocks(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut at = 0;
    let mut open: Option<(String, usize)> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        match &open {
            None if trimmed.starts_with("```") => {
                let spec = trimmed
                    .split_whitespace()
                    .find_map(|word| word.strip_prefix("golden="));
                // A plain fence opens a block too; `String::new()` marks it as not checked.
                open = Some((spec.unwrap_or("").to_string(), at + line.len()));
            }
            Some((spec, start)) if trimmed == "```" => {
                if !spec.is_empty() {
                    blocks.push(Block { spec: spec.clone(), body: *start..at });
                }
                open = None;
            }
            _ => {}
        }
        at += line.len();
    }
    blocks
}

fn region(spec: &str) -> String {
    let (file, name) = spec
        .split_once('#')
        .unwrap_or_else(|| panic!("`golden={spec}` needs `path.rs#region`"));
    let source = read(&repository().join("golden").join(file));
    extract_region(&source, name).unwrap_or_else(|e| panic!("LLM.md `golden={spec}`: {e}"))
}

#[test]
fn every_golden_example_in_the_guide_matches_the_code() {
    let mut count = 0;
    let mut stale = Vec::new();
    let update = std::env::var("KERVAN_UPDATE_LLM").is_ok_and(|v| v == "1");
    for path in guide_files() {
        let text = read(&path);
        let blocks = golden_blocks(&text);
        count += blocks.len();
        if update {
            let mut updated = text.clone();
            for block in blocks.iter().rev() {
                updated.replace_range(block.body.clone(), &region(&block.spec));
            }
            if updated != text {
                std::fs::write(&path, updated).unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
            }
            continue;
        }
        for block in &blocks {
            if text[block.body.clone()] != region(&block.spec) {
                stale.push(format!("{}: {}", path.display(), block.spec));
            }
        }
    }
    assert!(count >= 5, "the guide should take its canonical examples from golden");
    assert!(
        stale.is_empty(),
        "guide examples differ from golden: {stale:?}. Run `KERVAN_UPDATE_LLM=1 cargo test -p kervan-docs llm_examples`, then read the diff"
    );
}

#[test]
fn every_golden_path_the_guide_names_exists() {
    let text: String = guide_files()
        .iter()
        .map(|p| read(p))
        .collect::<Vec<_>>()
        .join("\n");
    let mut missing = Vec::new();
    for (at, _) in text.match_indices("golden/") {
        let path: String = text[at..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '.' | '-'))
            .collect();
        let path = path.trim_end_matches('.');
        if path.ends_with(".rs") && !repository().join(path).is_file() {
            missing.push(path.to_string());
        }
    }
    assert!(missing.is_empty(), "the guide names files that do not exist: {missing:?}");
}

/// The targets of the markdown links `[..](..)` in `text`, outside code blocks.
fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        for (at, _) in line.match_indices("](") {
            let rest = &line[at + 2..];
            if let Some(end) = rest.find(')') {
                out.push(rest[..end].to_string());
            }
        }
    }
    out
}

#[test]
fn every_link_between_guide_files_works() {
    let mut broken = Vec::new();
    for path in guide_files() {
        let dir = path.parent().expect("a folder");
        for target in links(&read(&path)) {
            if target.starts_with("http") || target.starts_with('#') {
                continue;
            }
            let file = target.split('#').next().unwrap_or_default();
            if !dir.join(file).is_file() {
                broken.push(format!("{}: {target}", path.display()));
            }
        }
    }
    assert!(broken.is_empty(), "broken links in the guide: {broken:?}");
}

#[test]
fn the_index_names_every_topic_file() {
    let index = links(&read(&repository().join("LLM.md")));
    let unlisted: Vec<String> = guide_files()
        .iter()
        .skip(1)
        .filter_map(|path| path.file_name()?.to_str().map(|name| format!("llm/{name}")))
        .filter(|name| !index.contains(name))
        .collect();
    assert!(unlisted.is_empty(), "LLM.md's index does not name {unlisted:?}; add a row for each");
}

#[test]
fn the_website_shows_the_pointer_kervan_new_writes() {
    let guide = read(&repository().join("crates/kervan/src/guide.rs"));
    let pointer = guide
        .split("pub const POINTER: &str = r#\"")
        .nth(1)
        .and_then(|rest| rest.split("\"#;").next())
        .expect("POINTER in guide.rs");
    let page = read(&repository().join("website/content/01-getting-started/05-guide-for-agents.md"));
    assert!(
        page.contains(&format!("````markdown title=LLM.md\n{pointer}````")),
        "copy kervan::guide::POINTER to the \"Guide for coding agents\" page"
    );
}
