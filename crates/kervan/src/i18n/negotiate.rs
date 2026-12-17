/// The app's languages: `Api::languages(["en", "tr"], "en")`. Without it: English only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Languages {
    pub(crate) supported: Vec<&'static str>,
    pub(crate) default: &'static str,
}

impl Default for Languages {
    fn default() -> Self {
        Self { supported: vec!["en"], default: "en" }
    }
}

impl Languages {
    pub(crate) fn new(supported: impl IntoIterator<Item = &'static str>, default: &'static str) -> Self {
        Self { supported: supported.into_iter().collect(), default }
    }

    /// The language for this `Accept-Language` header.
    pub fn choose(&self, header: Option<&str>) -> &'static str {
        negotiate(header, &self.supported, self.default)
    }
}

/// Most preferences read from one header; the rest is ignored (a header is client input).
const MAX_PREFERENCES: usize = 20;

/// The Axe API algorithm:
///
/// 1. `*` (or no header) → the default.
/// 2. Preferences sorted by `q` (default 1), highest first.
/// 3. Perfect match: the first preference whose full tag is supported.
/// 4. Any match: the first preference whose base language (`fr` of `fr-CH`) is supported.
/// 5. Both: the perfect match if its q is ≥ the any match's, else the any match's base.
///    One of them: that one. None: the default.
///
/// Matching ignores case; the result is always one of `supported` (or the default).
pub fn negotiate(header: Option<&str>, supported: &[&'static str], default: &'static str) -> &'static str {
    let Some(header) = header.map(str::trim).filter(|h| !h.is_empty() && *h != "*") else {
        return default;
    };
    let mut preferences: Vec<(&str, f32)> = header
        .split(',')
        .take(MAX_PREFERENCES)
        .filter_map(|part| {
            let mut pieces = part.split(';');
            let tag = pieces.next()?.trim();
            let q = pieces
                .filter_map(|p| p.trim().strip_prefix("q="))
                .next()
                .map(|q| {
                    q.trim()
                        .parse::<f32>()
                        .ok()
                        .filter(|q| q.is_finite() && (0.0..=1.0).contains(q))
                        .unwrap_or(0.0)
                })
                .unwrap_or(1.0);
            (!tag.is_empty() && tag != "*" && q > 0.0).then_some((tag, q))
        })
        .collect();
    // Stable: equal q keeps header order.
    preferences.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    let find = |tag: &str| {
        supported
            .iter()
            .copied()
            .find(|s| s.eq_ignore_ascii_case(tag))
    };
    let base = |tag: &str| tag.split('-').next().unwrap_or(tag).to_string();
    let perfect = preferences
        .iter()
        .find_map(|(tag, q)| find(tag).map(|s| (s, *q)));
    let any = preferences
        .iter()
        .find_map(|(tag, q)| find(&base(tag)).map(|s| (s, *q)));
    match (perfect, any) {
        (Some((p, pq)), Some((a, aq))) => {
            if pq >= aq {
                p
            } else {
                a
            }
        }
        (Some((p, _)), None) => p,
        (None, Some((a, _))) => a,
        (None, None) => default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUPPORTED: [&str; 3] = ["en-GB", "en", "de"];

    #[test]
    fn follows_the_axe_api_algorithm() {
        assert_eq!(negotiate(None, &SUPPORTED, "en"), "en");
        assert_eq!(negotiate(Some("*"), &SUPPORTED, "en"), "en");
        assert_eq!(negotiate(Some("fr-CH, fr;q=0.9, en;q=0.8, de;q=0.7, *;q=0.5"), &SUPPORTED, "en-GB"), "en");
        assert_eq!(negotiate(Some("en-GB"), &SUPPORTED, "de"), "en-GB");
        assert_eq!(negotiate(Some("en-US"), &SUPPORTED, "de"), "en", "base match");
        assert_eq!(negotiate(Some("de;q=0.4, en-GB;q=0.9"), &SUPPORTED, "en"), "en-GB", "q order");
        assert_eq!(negotiate(Some("DE"), &SUPPORTED, "en"), "de", "case");
        assert_eq!(negotiate(Some("fr"), &SUPPORTED, "en-GB"), "en-GB", "nothing matches");
        assert_eq!(negotiate(Some("de;q=abc, en"), &SUPPORTED, "en-GB"), "en", "a bad q counts as 0");
    }
}
