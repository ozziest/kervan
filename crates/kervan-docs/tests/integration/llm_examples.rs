//! LLM.md is a plain file (agents read it raw), so its examples cannot be pulled from golden at
//! build time like the website's. Instead a block names its source in the fence,
//! ```` ```rust golden=src/lib.rs#app ````, holds a copy of that region, and this test fails
//! when the copy and the code differ. `KERVAN_UPDATE_LLM=1` rewrites the copies from golden.
//!
//! A second test checks that every `golden/...` path LLM.md mentions exists.

use std::path::{Path, PathBuf};

use kervan_docs::markdown::golden::extract_region;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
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
fn every_golden_example_in_llm_md_matches_the_code() {
    let path = repository().join("LLM.md");
    let text = read(&path);
    let blocks = golden_blocks(&text);
    assert!(blocks.len() >= 5, "LLM.md should take its canonical examples from golden");

    if std::env::var("KERVAN_UPDATE_LLM").is_ok_and(|v| v == "1") {
        let mut updated = text.clone();
        for block in blocks.iter().rev() {
            updated.replace_range(block.body.clone(), &region(&block.spec));
        }
        std::fs::write(&path, updated).unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
        return;
    }

    let stale: Vec<&str> = blocks
        .iter()
        .filter(|block| text[block.body.clone()] != region(&block.spec))
        .map(|block| block.spec.as_str())
        .collect();
    assert!(
        stale.is_empty(),
        "LLM.md examples differ from golden: {stale:?}. Run `KERVAN_UPDATE_LLM=1 cargo test -p kervan-docs llm_examples`, then read the diff"
    );
}

#[test]
fn every_golden_path_llm_md_names_exists() {
    let text = read(&repository().join("LLM.md"));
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
    assert!(missing.is_empty(), "LLM.md names files that do not exist: {missing:?}");
}
