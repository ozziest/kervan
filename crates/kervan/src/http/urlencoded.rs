//! `application/x-www-form-urlencoded` decoding: query strings (lenient) and request bodies
//! (strict).

use crate::error::{ApiError, Halt};
use serde_json::{Map, Value};

/// Query string pairs. Lenient: a bad `%` escape stays as written, invalid UTF-8 becomes `�`.
pub(crate) fn pairs_lossy(raw: &str) -> Vec<(String, String)> {
    split(raw)
        .map(|(k, v)| (lossy(&decode(k)), lossy(&decode(v))))
        .collect()
}

/// A form body as a JSON object of strings. Strict: invalid UTF-8 and a key sent twice are
/// errors, because guessing which value the client meant could store the wrong one.
pub(crate) fn body_object(raw: &[u8]) -> Result<Map<String, Value>, Halt> {
    let not_utf8 = || ApiError::bad_request("body.not_utf8", "The request body is not valid UTF-8.");
    let raw = std::str::from_utf8(raw).map_err(|_| not_utf8())?;
    let mut object = Map::new();
    for (k, v) in split(raw.trim()) {
        let key = String::from_utf8(decode(k)).map_err(|_| not_utf8())?;
        let value = String::from_utf8(decode(v)).map_err(|_| not_utf8())?;
        if object.contains_key(&key) {
            return Err(ApiError::bad_request("body.duplicate_field", "A field is sent more than once.").into());
        }
        object.insert(key, Value::String(value));
    }
    Ok(object)
}

fn split(raw: &str) -> impl Iterator<Item = (&str, &str)> {
    raw.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `+` → space, `%XX` → byte; a malformed escape is kept as written.
fn decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h * 16 + l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    out
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_trailing_percent() {
        assert_eq!(decode("a%"), b"a%");
        assert_eq!(decode("a%4"), b"a%4");
        assert_eq!(decode("a%41"), b"aA");
    }

    #[test]
    fn body_is_strict() {
        let ok = body_object(b"name=Ada+L.&age=36&empty=")
            .ok()
            .unwrap_or_default();
        assert_eq!(Value::Object(ok), serde_json::json!({ "name": "Ada L.", "age": "36", "empty": "" }));
        assert!(body_object(b"a=1&a=2").is_err_and(|e| e.to_string().contains("body.duplicate_field")));
        assert!(body_object(b"a=%FF").is_err(), "invalid UTF-8");
        assert!(body_object(&[0x61, 0x3d, 0xff]).is_err());
    }
}
