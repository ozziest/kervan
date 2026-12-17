//! `kervan llm` and the stale-guide warning: which `LLM.md` is the right one.

use kervan::serde_json::json;
use kervan_cli::guide::{Located, from_metadata, update};

fn metadata(root: &str, packages: &[(&str, &str, &str)]) -> kervan::serde_json::Value {
    let packages: Vec<_> = packages
        .iter()
        .map(|(name, version, manifest)| json!({"name": name, "version": version, "manifest_path": manifest}))
        .collect();
    json!({"workspace_root": root, "packages": packages})
}

#[test]
fn finds_the_kervan_crate_in_use() {
    let found = from_metadata(&metadata(
        "/work/my-api",
        &[
            ("my-api", "0.1.0", "/work/my-api/Cargo.toml"),
            ("kervan", "0.0.3", "/home/me/.cargo/registry/src/x/kervan-0.0.3/Cargo.toml"),
        ],
    ))
    .expect("found");
    assert_eq!(found.version, "0.0.3");
    assert_eq!(found.root, std::path::PathBuf::from("/work/my-api"));
    assert!(found.crate_dir.ends_with("kervan-0.0.3"));
}

#[test]
fn refuses_no_kervan_or_two_versions() {
    let none = from_metadata(&metadata("/w", &[("my-api", "0.1.0", "/w/Cargo.toml")])).unwrap_err();
    assert!(none.contains("does not depend"), "{none}");
    let two =
        from_metadata(&metadata("/w", &[("kervan", "0.0.3", "/a/Cargo.toml"), ("kervan", "0.0.4", "/b/Cargo.toml")]))
            .unwrap_err();
    assert!(two.contains("0.0.3, 0.0.4"), "{two}");
}

#[test]
fn update_copies_the_guide_of_the_crate_in_use() {
    let project = tempfile::tempdir().expect("tmp");
    let krate = tempfile::tempdir().expect("tmp");
    let located = Located {
        root: project.path().to_path_buf(),
        version: "0.0.4".to_string(),
        crate_dir: krate.path().to_path_buf(),
    };
    let missing = update(&located).unwrap_err();
    assert!(missing.contains("no LLM.md"), "{missing}");

    std::fs::write(krate.path().join("LLM.md"), "# Guide\n\nKervan version: 0.0.4\n").expect("write");
    std::fs::write(project.path().join("LLM.md"), "# Guide\n\nKervan version: 0.0.3\n").expect("write");
    assert_eq!(update(&located).expect("update"), "LLM.md updated: Kervan 0.0.3 → 0.0.4");
    assert_eq!(update(&located).expect("again"), "LLM.md is already the guide of Kervan 0.0.4");
    let text = std::fs::read_to_string(project.path().join("LLM.md")).expect("read");
    assert!(text.contains("Kervan version: 0.0.4"));
}

#[test]
fn new_projects_get_the_current_guide() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = kervan_cli::new::create(dir.path(), "my-api", None).expect("create");
    let written = std::fs::read_to_string(root.join("LLM.md")).expect("read");
    assert_eq!(written, kervan::guide::TEXT, "the CLI and the kervan crate ship the same LLM.md");
    assert_eq!(kervan::guide::version_of(&written), Some(env!("CARGO_PKG_VERSION")));
}
