//! Bodies as the inspector keeps them: JSON and forms parsed and masked, other text as is,
//! anything else (or anything too large) only described. A body is never cut in the middle:
//! a cut JSON text could no longer be masked.

use serde_json::Value;

use super::collect::MAX_BODY;
use super::mask::{Mask, url_pairs};

/// `bytes` is at most `MAX_BODY` long; `size` is the full size.
pub(crate) fn body(bytes: &[u8], content_type: &str, size: usize, mask: &Mask) -> Value {
    if size == 0 || bytes.iter().all(u8::is_ascii_whitespace) {
        return Value::Null;
    }
    let kind = content_type.to_ascii_lowercase();
    if size > MAX_BODY {
        return described(&kind, size, "over the 64 KB limit, not kept");
    }
    if kind.starts_with("multipart/form-data") {
        return described(&kind, size, "multipart, not kept");
    }
    if kind.starts_with("application/x-www-form-urlencoded") {
        return mask.pairs(url_pairs(bytes));
    }
    if kind.is_empty() || kind.contains("json") {
        if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
            return mask.json(value);
        }
        if !kind.is_empty() {
            return described(&kind, size, "not valid JSON, not kept");
        }
    }
    if kind.starts_with("text/")
        && !kind.starts_with("text/html")
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        return Value::from(text);
    }
    described(&kind, size, "not kept")
}

fn described(kind: &str, size: usize, why: &str) -> Value {
    let kind = if kind.is_empty() { "no content type" } else { kind };
    Value::from(format!("({kind}, {size} bytes; {why})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kinds() {
        let mask = Mask::new(&[]);
        let b = |bytes: &[u8], kind: &str| body(bytes, kind, bytes.len(), &mask);
        assert_eq!(b(br#"{"password":"x","a":1}"#, "application/json"), json!({ "password": "[masked]", "a": 1 }));
        assert_eq!(b(b"a=1&token=t", "application/x-www-form-urlencoded"), json!({ "a": "1", "token": "[masked]" }));
        assert_eq!(b(b"hello", "text/plain; charset=utf-8"), json!("hello"));
        assert_eq!(b(b"", "application/json"), Value::Null);
        assert_eq!(b(b"{oops", "application/json"), json!("(application/json, 5 bytes; not valid JSON, not kept)"));
        assert_eq!(b(b"<p>", "text/html"), json!("(text/html, 3 bytes; not kept)"));
        assert_eq!(b(&[0xff, 0x00], "image/png"), json!("(image/png, 2 bytes; not kept)"));
        assert_eq!(
            body(b"{}", "application/json", MAX_BODY + 1, &mask),
            json!(format!("(application/json, {} bytes; over the 64 KB limit, not kept)", MAX_BODY + 1))
        );
    }
}
