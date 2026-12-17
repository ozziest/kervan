//! The inspector panel (crates/kervan/src/inspector/panel) wears the docs site's look: its
//! tokens and fonts must stay byte-for-byte the site's.

use std::path::Path;

fn read(path: &str) -> Vec<u8> {
    let full = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    std::fs::read(&full).unwrap_or_else(|e| panic!("cannot read {}: {e}", full.display()))
}

#[test]
fn the_inspector_uses_the_site_tokens_and_fonts() {
    for (site, panel) in [
        ("website/theme/assets/css/tokens.css", "crates/kervan/src/inspector/panel/css/tokens.css"),
        (
            "website/theme/assets/fonts/Geist-Variable.woff2",
            "crates/kervan/src/inspector/panel/fonts/Geist-Variable.woff2",
        ),
        (
            "website/theme/assets/fonts/GeistMono-Variable.woff2",
            "crates/kervan/src/inspector/panel/fonts/GeistMono-Variable.woff2",
        ),
        ("website/theme/assets/favicon.svg", "crates/kervan/src/inspector/panel/favicon.svg"),
        ("website/theme/assets/fonts/OFL-Geist.txt", "crates/kervan/src/inspector/panel/fonts/OFL-Geist.txt"),
    ] {
        assert!(read(site) == read(panel), "{panel} differs from {site}: copy the site's file over it");
    }
}
