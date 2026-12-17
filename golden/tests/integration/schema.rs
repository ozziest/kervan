//! The committed `src/schema` must be exactly what `kervan schema pull` generates from the
//! migrated database, on both backends.

use crate::common::each_backend;

#[tokio::test]
async fn generated_schema_matches_both_backends() {
    each_backend(|env| async move {
        let found = kervan_cli::introspect::read(&env.url, &["_sqlx_migrations".to_string()])
            .await
            .expect("introspect");
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        let toml = std::fs::read_to_string(format!("{}/kervan.toml", env!("CARGO_MANIFEST_DIR"))).unwrap_or_default();
        let structs = kervan_cli::config::structs(&toml).expect("[structs]");
        for (name, content) in kervan_cli::codegen::generate_with(&found.tables, structs.as_ref()).expect("codegen") {
            let committed = std::fs::read_to_string(format!("{}/src/schema/{name}", env!("CARGO_MANIFEST_DIR")))
                .unwrap_or_default();
            assert_eq!(
                committed, content,
                "[{}] src/schema/{name} is out of date: run `kervan schema pull`",
                env.backend
            );
        }
    })
    .await;
}
