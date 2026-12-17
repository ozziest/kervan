//! `Api::docs_ui("/docs")`: an API reference page for the OpenAPI document, drawn by Scalar
//! (MIT, <https://github.com/scalar/scalar>), loaded from the jsDelivr CDN.
//!
//! What keeps the page safe:
//!
//! - The script is one pinned file with its SRI hash (`integrity`): if the CDN ever serves
//!   other bytes, the browser refuses to run them. The hash was taken from the npm package and
//!   checked to equal the CDN's bytes (`scripts/scalar-pin.sh`).
//! - A Content-Security-Policy allows only that script and the one fixed inline script (by its
//!   hash), and lets the page talk to this server only (`connect-src 'self'`). Telemetry, the
//!   AI agent and the button to Scalar's hosted client are switched off in the config; the CSP
//!   would block their requests anyway.
//! - The server answers with fixed text built once at build time. It reads nothing from the
//!   request.
//!
//! Upgrading Scalar: run `scripts/scalar-pin.sh <version>` and copy its output here.

/// Pinned Scalar API Reference version.
pub const SCALAR_VERSION: &str = "1.86.1";
const SCALAR_URL: &str = "https://cdn.jsdelivr.net/npm/@scalar/api-reference@1.86.1/dist/browser/standalone.js";
const SCALAR_SRI: &str = "sha384-v1p/+OBXCeOjkLrNN8uhg7ZOlv9i0cnHZzvLyo2n6tk/P+xsqdL3Lqj89PT3V1Ly";

/// The only inline script. Fixed text (the document URL comes from a data attribute), so its
/// CSP hash is a constant.
const INIT: &str = "Scalar.createApiReference('#app',{url:document.getElementById('app').dataset.openapi,telemetry:false,agent:{disabled:true},hideClientButton:true,showDeveloperTools:'never'})";
const INIT_HASH: &str = "sha256-bYbjO6ZtwO/9OVQRhfQYAzn4D49ot8YL/URDur9IC8A=";

/// The page. `openapi_path` is where the document is served; `title` is the document's
/// `info.title`. Both are HTML-escaped.
pub(crate) fn page(openapi_path: &str, title: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n</head>\n<body>\n\
         <div id=\"app\" data-openapi=\"{path}\"></div>\n\
         <script src=\"{SCALAR_URL}\" integrity=\"{SCALAR_SRI}\" crossorigin=\"anonymous\"></script>\n\
         <script>{INIT}</script>\n</body>\n</html>\n",
        title = escape(title),
        path = escape(openapi_path),
    )
}

/// Response headers of the page.
pub(crate) fn headers() -> Vec<(&'static str, String)> {
    let csp = format!(
        "default-src 'none'; script-src https://cdn.jsdelivr.net '{INIT_HASH}'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    vec![
        ("content-security-policy", csp),
        ("x-content-type-options", "nosniff".to_string()),
        ("referrer-policy", "no-referrer".to_string()),
    ]
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use sha2::{Digest, Sha256};

    #[test]
    fn the_csp_hash_is_the_hash_of_the_inline_script() {
        let digest = Sha256::digest(INIT.as_bytes());
        let hash = format!("sha256-{}", base64::engine::general_purpose::STANDARD.encode(digest));
        assert_eq!(hash, INIT_HASH, "INIT changed: update INIT_HASH");
    }

    #[test]
    fn the_page_escapes_and_pins() {
        let html = page("/openapi.json", "A <b>\"title\"</b> & more");
        assert!(html.contains("<title>A &lt;b&gt;&quot;title&quot;&lt;/b&gt; &amp; more</title>"), "{html}");
        assert!(html.contains("data-openapi=\"/openapi.json\""));
        assert!(html.contains(&format!("integrity=\"{SCALAR_SRI}\"")));
        assert!(SCALAR_URL.contains(&format!("@{SCALAR_VERSION}/")), "URL and version agree");
        assert!(html.contains(&format!("<script>{INIT}</script>")));
    }
}
