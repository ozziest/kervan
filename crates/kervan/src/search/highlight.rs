//! Highlighting: which words of a returned value match the search text.
//!
//! The text marked is the value in the response (after the view), never the engine's copy, so
//! a stale index cannot show old text and a view that changes a value is respected. The output
//! is plain parts, no HTML: `[{"text": "Learn "}, {"text": "Rust", "match": true}]`.

use serde_json::{Value, json};

use super::text::{close, words};

/// A value up to this many characters is returned whole; a longer one in fragments of about
/// this size around the matches.
pub const FRAGMENT_CHARS: usize = 150;
/// The most fragments per field.
pub const MAX_FRAGMENTS: usize = 3;
/// How far a fragment starts before its first match.
const LEAD: usize = 40;

/// The fragments of `text` that hold a word matching `wanted` (the search text's words), each a
/// list of parts. Empty when no word matches. `exact`: no typo tolerance, as on the index.
pub(crate) fn fragments(text: &str, wanted: &[String], exact: bool) -> Vec<Value> {
    let chars: Vec<char> = text.chars().collect();
    let hits = matches(&chars, wanted, exact);
    if hits.is_empty() {
        return Vec::new();
    }
    windows(&chars, &hits)
        .into_iter()
        .map(|(start, end)| parts(&chars, &hits, start, end))
        .collect()
}

/// The search text's words, as `fragments` wants them.
pub(crate) fn wanted(text: &str) -> Vec<String> {
    words(text)
}

/// Character ranges of the words that match.
fn matches(chars: &[char], wanted: &[String], exact: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_alphanumeric() {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect::<String>().to_lowercase();
        if wanted
            .iter()
            .any(|w| *w == word || (!exact && close(&word, w)))
        {
            out.push((start, i));
        }
    }
    out
}

/// The character windows to show: the whole text when short, else up to `MAX_FRAGMENTS`
/// windows around the matches, merged when they overlap, cut at spaces where possible.
fn windows(chars: &[char], hits: &[(usize, usize)]) -> Vec<(usize, usize)> {
    if chars.len() <= FRAGMENT_CHARS {
        return vec![(0, chars.len())];
    }
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &(start, end) in hits {
        if out.last().is_some_and(|&(_, last_end)| end <= last_end) {
            continue;
        }
        let from = snap_start(chars, start.saturating_sub(LEAD), start);
        let to = snap_end(chars, (from + FRAGMENT_CHARS).min(chars.len()).max(end), end);
        match out.last_mut() {
            Some(last) if from <= last.1 => last.1 = to.max(last.1),
            _ => {
                if out.len() == MAX_FRAGMENTS {
                    break;
                }
                out.push((from, to));
            }
        }
    }
    out
}

/// Moves a start forward to just after a space, if one is between `at` and `limit`.
fn snap_start(chars: &[char], at: usize, limit: usize) -> usize {
    if at == 0 {
        return 0;
    }
    (at..limit)
        .find(|&i| chars[i - 1].is_whitespace())
        .unwrap_or(at)
}

/// Moves an end back to a space, if one is between `limit` and `at`.
fn snap_end(chars: &[char], at: usize, limit: usize) -> usize {
    if at >= chars.len() {
        return chars.len();
    }
    (limit..=at)
        .rev()
        .find(|&i| chars[i].is_whitespace())
        .unwrap_or(at)
}

/// `[start, end)` as parts, the matches flagged.
fn parts(chars: &[char], hits: &[(usize, usize)], start: usize, end: usize) -> Value {
    let text = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
    let mut out = Vec::new();
    let mut at = start;
    for &(s, e) in hits.iter().filter(|&&(s, e)| s >= start && e <= end) {
        if s > at {
            out.push(json!({ "text": text(at, s) }));
        }
        out.push(json!({ "text": text(s, e), "match": true }));
        at = e;
    }
    if at < end {
        out.push(json!({ "text": text(at, end) }));
    }
    Value::Array(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(fragment: &Value) -> String {
        fragment
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| match p["match"].as_bool() {
                Some(true) => format!("[{}]", p["text"].as_str().unwrap_or("")),
                _ => p["text"].as_str().unwrap_or("").to_string(),
            })
            .collect()
    }

    #[test]
    fn marks_words_case_and_typos_aside() {
        let out = fragments("Learn Rust: rusty <b>RUST</b>", &wanted("rust"), false);
        assert_eq!(out.len(), 1);
        assert_eq!(marked(&out[0]), "Learn [Rust]: [rusty] <b>[RUST]</b>");
        assert_eq!(out[0][1], json!({ "text": "Rust", "match": true }));
        assert_eq!(out[0][0], json!({ "text": "Learn " }), "no match flag on plain parts");
        let exact = fragments("Learn Rust: rusty", &wanted("rust"), true);
        assert_eq!(marked(&exact[0]), "Learn [Rust]: rusty");
        assert!(fragments("Gardening", &wanted("rust"), false).is_empty());
    }

    #[test]
    fn long_text_in_fragments_around_the_matches() {
        let filler = "lorem ipsum dolor sit amet ".repeat(20);
        let text = format!("{filler}first rust here {filler}second rust there {filler}");
        let out = fragments(&text, &wanted("rust"), true);
        assert_eq!(out.len(), 2);
        for fragment in &out {
            let shown = marked(fragment);
            assert!(shown.contains("[rust]"), "{shown}");
            assert!(shown.chars().count() <= FRAGMENT_CHARS + 2, "{shown}");
            assert!(!shown.starts_with(' ') && shown.starts_with(|c: char| c.is_alphanumeric()), "{shown}");
        }
        let many = format!("{filler}rust {filler}rust {filler}rust {filler}rust {filler}");
        assert_eq!(fragments(&many, &wanted("rust"), true).len(), MAX_FRAGMENTS);
    }
}
