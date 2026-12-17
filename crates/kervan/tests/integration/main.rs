//! The integration tests of this crate, built as one test binary. Every test file is a module
//! here: a new file needs its `mod` line below, or it is not compiled and its tests do not run.

mod common;
#[path = "common/openapi_check.rs"]
mod openapi_check;

mod auth;
mod build_errors;
mod bulk;
mod cache;
mod cli;
mod client_ip;
mod crud;
mod cursor_pagination;
mod custom_routes;
mod dates;
mod docs_ui;
mod drift;
mod enums;
mod explain;
mod filter_reference;
mod filtered_writes;
mod fixed_relations;
mod form_body;
mod health;
mod hooks;
mod i18n;
mod include;
mod include_reference;
mod inspector;
mod layers;
mod list_all;
mod many_to_many;
mod mcp;
mod metrics;
mod middleware;
mod migrations;
mod more_rules;
mod nested;
mod nested_changes;
mod nested_doc_examples;
mod nested_server_values;
mod nested_writes;
mod no_inlined_values;
mod openapi;
mod openapi_documented;
#[cfg(feature = "otel")]
mod otel;
mod patch;
mod policy;
mod pool;
mod portable_ddl;
mod query;
mod rate_limit;
mod raw_sql;
#[cfg(feature = "redis")]
mod redis_store;
mod references;
mod rule_reference;
mod rules;
mod scope;
mod scope_tree;
mod search;
#[cfg(feature = "opensearch")]
mod search_opensearch;
mod shutdown;
mod soft_delete;
mod statements;
mod tls;
mod upload;
mod upsert;
mod version;
mod view;
mod view_reference;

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
