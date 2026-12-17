//! The integration tests of this crate, built as one test binary. Every test file is a module
//! here: a new file needs its `mod` line below, or it is not compiled and its tests do not run.

mod common;
#[path = "../../../crates/kervan/tests/integration/common/openapi_check.rs"]
mod openapi_check;

mod auth;
mod health;
mod layers;
mod mcp;
mod notes;
mod openapi;
mod post_tags;
mod posts;
mod schema;
mod tags;
mod uploads;
mod users;

/// Guards the note at the top: a test file without a `mod` line here would be skipped silently.
#[test]
fn every_test_file_is_a_module() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/integration");
    let main = include_str!("main.rs");
    let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let is_module = path.extension().is_some_and(|e| e == "rs") || path.join("mod.rs").is_file();
        if is_module && stem != "main" {
            assert!(main.contains(&format!("\nmod {stem};")), "{} is not in tests/integration/main.rs", path.display());
        }
    }
}
