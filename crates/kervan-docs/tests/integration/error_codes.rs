//! Every startup error code the framework can report is explained in two places: the website's
//! errors page and llm/errors.md (the guide for agents). This test keeps both lists in step with the code.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every `KERVAN-E` followed by three digits in `text`.
fn codes_in(text: &str) -> BTreeSet<String> {
    let mut codes = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find("KERVAN-E") {
        let digits: String = rest[at + 8..].chars().take(3).collect();
        if digits.len() == 3 && digits.chars().all(|c| c.is_ascii_digit()) {
            codes.insert(format!("KERVAN-E{digits}"));
        }
        rest = &rest[at + 8..];
    }
    codes
}

/// The codes in every `.rs` file under `dir`, recursively.
fn codes_in_sources(dir: &Path, codes: &mut BTreeSet<String>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            codes_in_sources(&path, codes);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
            codes.extend(codes_in(&text));
        }
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

#[test]
fn every_error_code_is_documented() {
    let root = repository();
    let mut used = BTreeSet::new();
    codes_in_sources(&root.join("crates/kervan/src"), &mut used);
    assert!(!used.is_empty(), "no error codes found in crates/kervan/src");

    let documents = [root.join("website/content/05-api-and-clients/03-errors.md"), root.join("llm/errors.md")];
    for document in documents {
        let documented = codes_in(&read(&document));
        let missing: Vec<_> = used.difference(&documented).collect();
        assert!(missing.is_empty(), "{} does not explain {missing:?}", document.display());
        let stale: Vec<_> = documented.difference(&used).collect();
        assert!(stale.is_empty(), "{} explains codes the framework no longer has: {stale:?}", document.display());
    }
}

/// The request error codes in `text`: the first string literal after a constructor that takes
/// a code (`bad_request("filter.syntax", ..)`, `ApiError::new(StatusCode::CONFLICT, "conflict.busy", ..)`).
/// Comment lines are skipped: their codes are examples.
fn request_codes_in(text: &str) -> BTreeSet<String> {
    const FIRST: [&str; 5] = ["bad_request(", "not_found(", "unauthorized(", "forbidden(", "bad("];
    const SECOND: [&str; 2] = ["ApiError::new(", "Self::new("];
    let code_text: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut codes = BTreeSet::new();
    let mut take = |after: &str| {
        let after = after.trim_start();
        if let Some(rest) = after.strip_prefix('"')
            && let Some(end) = rest.find('"')
        {
            let code = &rest[..end];
            // `type.*` are field codes inside `errors` (`value/convert.rs`), not response codes.
            let shape = !code.is_empty()
                && code
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
            if shape && !code.starts_with("type.") {
                codes.insert(code.to_string());
            }
        }
    };
    for needle in FIRST {
        for (at, _) in code_text.match_indices(needle) {
            take(&code_text[at + needle.len()..]);
        }
    }
    for needle in SECOND {
        for (at, _) in code_text.match_indices(needle) {
            let rest = &code_text[at + needle.len()..];
            if let Some(comma) = rest.find(',') {
                take(&rest[comma + 1..]);
            }
        }
    }
    codes
}

/// The codes in the errors page's code table: rows `| <status> | `<code>` | ..`.
fn table_codes(page: &str) -> BTreeSet<String> {
    page.lines()
        .filter_map(|line| {
            let mut cells = line.split('|').map(str::trim).skip(1);
            let status = cells.next()?;
            let code = cells.next()?.strip_prefix('`')?.strip_suffix('`')?;
            (status.len() == 3 && status.chars().all(|c| c.is_ascii_digit())).then(|| code.to_string())
        })
        .collect()
}

#[test]
fn every_request_error_code_is_in_the_errors_table() {
    let root = repository();
    let mut used = BTreeSet::new();
    let mut files = Vec::new();
    collect_rs(&root.join("crates/kervan/src"), &mut files);
    for file in files {
        used.extend(request_codes_in(&read(&file)));
    }
    assert!(used.contains("item.not_found") && used.contains("internal"), "the scan finds codes: {used:?}");

    let documented = table_codes(&read(&root.join("website/content/05-api-and-clients/03-errors.md")));
    let missing: Vec<_> = used.difference(&documented).collect();
    assert!(missing.is_empty(), "the errors page's code table does not list {missing:?}");
    let stale: Vec<_> = documented.difference(&used).collect();
    assert!(stale.is_empty(), "the errors page lists codes the framework no longer has: {stale:?}");
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}
