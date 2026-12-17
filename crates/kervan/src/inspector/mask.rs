//! What the inspector never keeps in clear: secret headers, and any field, query parameter or
//! header whose name contains a masked word. The defaults cannot be switched off;
//! `Inspector::mask_fields` only adds words.

use serde_json::Value;

/// Shown in place of a masked value.
pub(crate) const MASKED: &str = "[masked]";

/// Compared after lowercasing and removing `-` and `_`: `api_key`, `Api-Key` and `apikey` match
/// the same word.
const DEFAULT_WORDS: &[&str] =
    &["password", "passwd", "secret", "token", "authorization", "cookie", "apikey", "session", "cardnumber", "cvv"];

#[derive(Debug, Clone)]
pub(crate) struct Mask {
    words: Vec<String>,
}

fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

impl Mask {
    pub(crate) fn new(extra: &[String]) -> Self {
        let mut words: Vec<String> = DEFAULT_WORDS.iter().map(|w| w.to_string()).collect();
        words.extend(extra.iter().map(|w| normalize(w)).filter(|w| !w.is_empty()));
        Self { words }
    }

    /// Whether a field, parameter or header with this name is masked.
    pub(crate) fn hides(&self, name: &str) -> bool {
        let name = normalize(name);
        self.words.iter().any(|w| name.contains(w.as_str()))
    }

    /// Headers as `[name, value]` pairs, masked by name.
    pub(crate) fn headers(&self, headers: &axum::http::HeaderMap) -> Value {
        let pairs = headers
            .iter()
            .map(|(name, value)| {
                let shown = if self.hides(name.as_str()) {
                    MASKED.to_string()
                } else {
                    String::from_utf8_lossy(value.as_bytes()).into_owned()
                };
                Value::from(vec![Value::from(name.as_str()), Value::from(shown)])
            })
            .collect();
        Value::Array(pairs)
    }

    /// `a=1&password=x` → `{ "a": "1", "password": "[masked]" }` (a repeated name keeps its last value).
    pub(crate) fn pairs<'a>(&self, pairs: impl Iterator<Item = (String, String)> + 'a) -> Value {
        let mut out = serde_json::Map::new();
        for (name, value) in pairs {
            let value = if self.hides(&name) { MASKED.to_string() } else { value };
            out.insert(name, Value::from(value));
        }
        Value::Object(out)
    }

    /// A JSON value with every masked field replaced, at any depth.
    pub(crate) fn json(&self, value: Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(name, value)| {
                        let value = if self.hides(&name) { Value::from(MASKED) } else { self.json(value) };
                        (name, value)
                    })
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.into_iter().map(|v| self.json(v)).collect()),
            other => other,
        }
    }
}

/// `a=1&b=%20` decoded into pairs (lossy: invalid UTF-8 is replaced).
pub(crate) fn url_pairs(text: &[u8]) -> impl Iterator<Item = (String, String)> + '_ {
    text.split(|b| *b == b'&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut halves = part.splitn(2, |b| *b == b'=');
            let name = decode(halves.next().unwrap_or_default());
            let value = decode(halves.next().unwrap_or_default());
            (name, value)
        })
}

fn decode(part: &[u8]) -> String {
    let mut out = Vec::with_capacity(part.len());
    let mut i = 0;
    while i < part.len() {
        match part[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < part.len() => {
                let hex = std::str::from_utf8(&part[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_match_without_case_or_separators() {
        let mask = Mask::new(&["iban".to_string()]);
        for name in ["password", "new_password", "Authorization", "X-Api-Key", "api_key", "IBAN", "refresh_token"] {
            assert!(mask.hides(name), "{name}");
        }
        for name in ["name", "email", "keyboard"] {
            assert!(!mask.hides(name), "{name}");
        }
    }

    #[test]
    fn json_is_masked_at_any_depth() {
        let mask = Mask::new(&[]);
        let value =
            json!({ "name": "Ada", "password": "x", "items": [{ "token": 1, "n": 2 }], "auth": { "secret": [1] } });
        assert_eq!(
            mask.json(value),
            json!({ "name": "Ada", "password": MASKED, "items": [{ "token": MASKED, "n": 2 }], "auth": { "secret": MASKED } })
        );
    }

    #[test]
    fn url_pairs_are_decoded_and_masked() {
        let mask = Mask::new(&[]);
        let pairs = mask.pairs(url_pairs(b"q=a+b%21&password=hunter2&bad=%zz&end=%2"));
        assert_eq!(pairs, json!({ "q": "a b!", "password": MASKED, "bad": "%zz", "end": "%2" }));
    }
}
