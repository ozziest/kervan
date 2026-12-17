//! Kervan's English message templates, by code.

mod en;

/// The English template of `code`.
pub(crate) fn template(code: &str) -> Option<&'static str> {
    en::template(code)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_code_has_an_english_template() {
        for code in super::en::KEYS {
            assert!(super::template(code).is_some(), "no template for {code}");
        }
    }
}
