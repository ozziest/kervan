//! `kervan llm` and the pointer `LLM.md`: which guide is the right one.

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
fn update_points_at_the_guide_of_the_crate_in_use() {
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
    let pointer = project.path().join("LLM.md");

    // No file: the pointer is written, and the guide's folder printed.
    let first = update(&located).expect("update");
    assert!(first.starts_with("LLM.md written"), "{first}");
    assert!(first.contains(&krate.path().display().to_string()), "{first}");
    assert_eq!(std::fs::read_to_string(&pointer).expect("read"), kervan::guide::POINTER);

    // The pointer already there: nothing written, the folder still printed.
    let again = update(&located).expect("again");
    assert!(again.starts_with("The guide of Kervan 0.0.4: "), "{again}");

    // An old full copy is replaced by the pointer.
    std::fs::write(&pointer, "# Guide\n\nKervan version: 0.0.3\n").expect("write");
    let replaced = update(&located).expect("replace");
    assert!(replaced.contains("copy of the guide of Kervan 0.0.3"), "{replaced}");
    assert_eq!(std::fs::read_to_string(&pointer).expect("read"), kervan::guide::POINTER);

    // The project's own file (no version line) is left alone.
    std::fs::write(&pointer, "# Our notes\n").expect("write");
    update(&located).expect("own file");
    assert_eq!(std::fs::read_to_string(&pointer).expect("read"), "# Our notes\n");
}

#[test]
fn new_projects_get_the_pointer() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = kervan_cli::new::create(dir.path(), "my-api", None).expect("create");
    let written = std::fs::read_to_string(root.join("LLM.md")).expect("read");
    assert_eq!(written, kervan::guide::POINTER);
    assert!(!kervan::guide::is_copy(&written), "a pointer never goes out of date");
}
