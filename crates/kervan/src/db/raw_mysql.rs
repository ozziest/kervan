//! Raw SQL on MySQL/MariaDB: `$1, $2 ..` → `?`, plus the order to bind the params in.
//!
//! **Security.** This changes SQL text, so the rules are strict:
//! - It only ever replaces a `$N` token with `?`. It never inserts a value, a quote or anything
//!   from a request into the SQL; params are still bound one by one. If it misread a `$N`, the
//!   result would be a wrong param count (an error before the query runs), not an injection.
//! - The SQL is a `&'static str` written in code (`Db::raw` takes nothing else).
//! - It reads the SQL the way the server does, under the session `sql_mode` that `mysql.rs` sets
//!   and checks on every connection (no `ANSI_QUOTES`, no `NO_BACKSLASH_ESCAPES`):
//!   - `'..'` and `".."` are strings, with `\x` escapes and doubled quotes;
//!   - `` `..` `` is an identifier, with doubled backticks;
//!   - `#..` and `-- ..` (a space or control character after `--`) run to the end of the line;
//!   - `/* .. */` is a comment, but `/*! .. */` is code: MySQL runs what is inside.
//! - Anything it cannot read for certain is refused: an unclosed string, identifier or comment;
//!   a `?` outside strings; a `$N` glued to a name (`price$1`, `$1x`, since `$` is legal in
//!   MySQL names); `$0`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The translated SQL, and for each `?` in it the 0-based index of the param it binds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Translated {
    pub sql: String,
    pub order: Vec<usize>,
}

/// `translate`, done once per SQL text.
pub(crate) fn translated(sql: &'static str) -> Result<Translated, String> {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, Translated>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(found) = cache.lock().unwrap_or_else(|p| p.into_inner()).get(sql) {
        return Ok(found.clone());
    }
    let done = translate(sql)?;
    cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(sql, done.clone());
    Ok(done)
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$' || !c.is_ascii()
}

pub(crate) fn translate(sql: &str) -> Result<Translated, String> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut order = Vec::new();
    // Inside `/*! .. */`: code, closed by the next `*/`.
    let mut in_versioned = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\'' | '"' | '`' => {
                let end = closing(&chars, i, c)?;
                out.extend(&chars[i..=end]);
                i = end + 1;
            }
            '#' => i = skip_line(&chars, i, &mut out),
            '-' if next == Some('-')
                && chars
                    .get(i + 2)
                    .is_none_or(|c| c.is_whitespace() || c.is_control()) =>
            {
                i = skip_line(&chars, i, &mut out);
            }
            '/' if next == Some('*') => {
                if chars.get(i + 2) == Some(&'!') {
                    if in_versioned {
                        return Err("a `/*!` inside another `/*! .. */` is not supported".into());
                    }
                    in_versioned = true;
                    out.push_str("/*");
                    i += 2;
                } else {
                    let end = (i + 2..chars.len().saturating_sub(1))
                        .find(|&j| chars[j] == '*' && chars[j + 1] == '/')
                        .ok_or("a `/*` comment is never closed")?;
                    out.extend(&chars[i..end + 2]);
                    i = end + 2;
                }
            }
            '*' if in_versioned && next == Some('/') => {
                in_versioned = false;
                out.push_str("*/");
                i += 2;
            }
            '?' => return Err("raw SQL uses `?`; write $1, $2 .. on every backend".into()),
            '$' if next.is_some_and(|c| c.is_ascii_digit()) => {
                if i > 0 && is_name_char(chars[i - 1]) {
                    return Err(format!(
                        "`{}` mixes a name and a $N placeholder; put a space or operator before the `$`",
                        near(&chars, i)
                    ));
                }
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && chars[end].is_ascii_digit() {
                    end += 1;
                }
                if chars.get(end).is_some_and(|&c| is_name_char(c)) {
                    return Err(format!("`{}`: a $N placeholder must not run into a name", near(&chars, i)));
                }
                let digits: String = chars[start..end].iter().collect();
                let n: usize = digits
                    .parse()
                    .map_err(|_| format!("${digits} is not a valid placeholder"))?;
                if n == 0 {
                    return Err("$0 is not a placeholder; they start at $1".into());
                }
                order.push(n - 1);
                out.push('?');
                i = end;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    if in_versioned {
        return Err("a `/*!` block is never closed".into());
    }
    Ok(Translated { sql: out, order })
}

/// The index of the quote that closes the string or identifier opened at `start`.
fn closing(chars: &[char], start: usize, quote: char) -> Result<usize, String> {
    let mut j = start + 1;
    while j < chars.len() {
        match chars[j] {
            // Backslash escapes exist in strings, not in backtick identifiers.
            '\\' if quote != '`' => j += 2,
            c if c == quote => {
                if chars.get(j + 1) == Some(&quote) {
                    j += 2; // doubled quote: still inside
                } else {
                    return Ok(j);
                }
            }
            _ => j += 1,
        }
    }
    let what = if quote == '`' { "identifier" } else { "string" };
    Err(format!("a {what} opened with {quote} is never closed"))
}

/// Copies a line comment through its newline; returns the next index.
fn skip_line(chars: &[char], start: usize, out: &mut String) -> usize {
    let end = (start..chars.len())
        .find(|&j| chars[j] == '\n')
        .map_or(chars.len(), |j| j + 1);
    out.extend(&chars[start..end]);
    end
}

fn near(chars: &[char], at: usize) -> String {
    let from = at.saturating_sub(10);
    let to = (at + 10).min(chars.len());
    chars[from..to].iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(sql: &str) -> (String, Vec<usize>) {
        let t = translate(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
        (t.sql, t.order)
    }

    #[test]
    fn placeholders_become_question_marks_in_order() {
        assert_eq!(
            ok("SELECT * FROM t WHERE a = $1 AND b = $2"),
            ("SELECT * FROM t WHERE a = ? AND b = ?".into(), vec![0, 1])
        );
        assert_eq!(ok("SELECT $2, $1, $2"), ("SELECT ?, ?, ?".into(), vec![1, 0, 1]), "reused and out of order");
        assert_eq!(ok("SELECT $10+$1"), ("SELECT ?+?".into(), vec![9, 0]));
        assert_eq!(ok("SELECT $1)"), ("SELECT ?)".into(), vec![0]));
    }

    #[test]
    fn strings_identifiers_and_comments_are_left_alone() {
        for sql in [
            "SELECT '$1'",
            "SELECT \"$1\"",
            "SELECT `$1`",
            "SELECT 'it''s $1'",
            "SELECT 'a\\'$1'",
            "SELECT \"a\\\"$1\"",
            "SELECT `a``$1`",
            "SELECT 1 # $1",
            "SELECT 1 -- $1",
            "SELECT 1 /* $1 */",
            "SELECT '?'",
            "SELECT 1 -- ?",
        ] {
            assert_eq!(ok(sql), (sql.to_string(), vec![]), "{sql}");
        }
        assert_eq!(ok("SELECT '$1' -- x\n, $1"), ("SELECT '$1' -- x\n, ?".into(), vec![0]));
        assert_eq!(
            ok("SELECT '\\\\', $1"),
            ("SELECT '\\\\', ?".into(), vec![0]),
            "an escaped backslash ends no string"
        );
    }

    #[test]
    fn dash_dash_needs_a_space_to_be_a_comment() {
        assert_eq!(ok("SELECT 5--$1"), ("SELECT 5--?".into(), vec![0]), "5 minus minus $1");
        assert_eq!(ok("SELECT 5 --\t$1"), ("SELECT 5 --\t$1".into(), vec![]));
    }

    #[test]
    fn versioned_comments_are_code() {
        assert_eq!(ok("SELECT 1 /*!80000 + $1 */"), ("SELECT 1 /*!80000 + ? */".into(), vec![0]));
        assert!(translate("SELECT /*! 1").is_err());
    }

    #[test]
    fn what_cannot_be_read_for_certain_is_refused() {
        for sql in [
            "SELECT 'open",
            "SELECT \"open",
            "SELECT `open",
            "SELECT 'a\\'",
            "SELECT 1 /* open",
            "SELECT ?",
            "SELECT $1 FROM t WHERE a = ?",
            "SELECT price$1 FROM t",
            "SELECT $1x",
            "SELECT $0",
        ] {
            assert!(translate(sql).is_err(), "{sql}");
        }
    }

    #[test]
    fn a_dollar_without_digits_is_a_name() {
        assert_eq!(ok("SELECT $a, b$ FROM t"), ("SELECT $a, b$ FROM t".into(), vec![]));
    }
}
