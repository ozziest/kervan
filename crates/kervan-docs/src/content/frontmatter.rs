//! The `+++` block at the top of every page.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontMatter {
    pub title: String,
    /// One sentence. It is shown in search results and link previews.
    pub description: String,
}

/// Parses the raw front matter, delimiters included, as comrak hands it over.
pub fn parse(raw: &str) -> Result<FrontMatter, String> {
    let body = raw
        .trim()
        .strip_prefix("+++")
        .and_then(|rest| rest.strip_suffix("+++"))
        .ok_or_else(|| "the front matter must start and end with a `+++` line".to_string())?;
    let front: FrontMatter = toml::from_str(body).map_err(|e| format!("invalid front matter: {}", e.message()))?;
    if front.title.trim().is_empty() {
        return Err("the front matter `title` is empty".to_string());
    }
    if front.description.trim().is_empty() {
        return Err("the front matter `description` is empty".to_string());
    }
    Ok(front)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title_and_description() {
        let front = parse("+++\ntitle = \"Hooks\"\ndescription = \"Business rules.\"\n+++\n").unwrap();
        assert_eq!(front, FrontMatter { title: "Hooks".into(), description: "Business rules.".into() });
    }

    #[test]
    fn rejects_unknown_keys_and_empty_values() {
        assert!(parse("+++\ntitle = \"A\"\ndescription = \"B\"\norder = 1\n+++").is_err());
        assert!(parse("+++\ntitle = \" \"\ndescription = \"B\"\n+++").is_err());
        assert!(parse("+++\ntitle = \"A\"\n+++").is_err());
    }
}
