//! Images in content. A page shows a picture from the theme's assets by its path there:
//! `![The inspector panel](screenshots/inspector.png)` is `website/theme/assets/screenshots/inspector.png`.
//! The build checks that the file exists and that the image has alt text, and rewrites the URL.

use std::path::Path;

/// The site URL of an image, or why it cannot be shown.
/// `assets` is `website/theme/assets`; `base_path` is the site's `base_path` setting.
pub fn resolve(url: &str, alt: &str, assets: &Path, base_path: &str) -> Result<String, String> {
    if alt.trim().is_empty() {
        return Err(format!("`{url}`: an image needs alt text: `![what it shows]({url})`"));
    }
    if url.starts_with('/') || url.contains("://") || url.contains('\\') {
        return Err(format!("`{url}`: name an image by its path in `website/theme/assets`, like `screenshots/a.png`"));
    }
    if url
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!("`{url}` must be a plain path inside `website/theme/assets`"));
    }
    if !assets.join(url).is_file() {
        return Err(format!("`{url}`: there is no file `website/theme/assets/{url}`"));
    }
    Ok(format!("{base_path}/assets/{url}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("kervan-docs-images-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        std::fs::write(dir.join("shots/a.png"), b"png").unwrap();
        dir
    }

    #[test]
    fn rewrites_an_existing_image() {
        assert_eq!(resolve("shots/a.png", "A", &assets(), "/kervan"), Ok("/kervan/assets/shots/a.png".into()));
        assert_eq!(resolve("shots/a.png", "A", &assets(), ""), Ok("/assets/shots/a.png".into()));
    }

    #[test]
    fn reports_bad_images() {
        let assets = assets();
        assert!(resolve("shots/a.png", " ", &assets, "").is_err());
        assert!(resolve("shots/missing.png", "A", &assets, "").is_err());
        assert!(resolve("/assets/shots/a.png", "A", &assets, "").is_err());
        assert!(resolve("https://example.com/a.png", "A", &assets, "").is_err());
        assert!(resolve("../shots/a.png", "A", &assets, "").is_err());
    }
}
