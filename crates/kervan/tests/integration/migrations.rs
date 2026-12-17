//! `kervan::migrate`: apply, status and revert on every backend, and the refusals with their fix.

use crate::common::each_backend;
use kervan::migrate::{MigrationStatus, Migrations};

fn ddl(_: &str) -> String {
    "CREATE TABLE unrelated (id INT)".to_string()
}

fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tmp");
    let write = |name: &str, sql: &str| std::fs::write(dir.path().join(name), sql).expect("write");
    write("0001_init.sql", "CREATE TABLE notes (id BIGINT PRIMARY KEY, body TEXT NOT NULL);");
    write("0002_tags.up.sql", "CREATE TABLE tags (id BIGINT PRIMARY KEY);");
    write("0002_tags.down.sql", "DROP TABLE tags;");
    dir
}

fn names(list: &[MigrationStatus]) -> Vec<(i64, &str, bool)> {
    list.iter()
        .map(|m| (m.version, m.name.as_str(), m.applied))
        .collect()
}

#[tokio::test]
async fn apply_status_and_revert() {
    each_backend(ddl, |t| async move {
        let dir = folder();
        let migrations = Migrations::new(dir.path());
        let status = migrations.status(&t.db).await.expect("status");
        assert_eq!(names(&status), [(1, "init", false), (2, "tags", false)], "[{}]", t.name);
        assert!(!status[0].reversible && status[1].reversible, "[{}]", t.name);

        let applied = migrations.run(&t.db).await.expect("run");
        assert_eq!(applied.len(), 2, "[{}]", t.name);
        assert_eq!(t.count("tags").await, 0, "[{}] the table exists", t.name);
        assert!(migrations.run(&t.db).await.expect("again").is_empty(), "[{}] nothing twice", t.name);

        let reverted = migrations.revert(&t.db).await.expect("revert");
        assert_eq!((reverted.version, reverted.applied), (2, false), "[{}]", t.name);
        let status = migrations.status(&t.db).await.expect("status");
        assert_eq!(names(&status), [(1, "init", true), (2, "tags", false)], "[{}]", t.name);

        let refused = migrations.revert(&t.db).await.expect_err("no down file");
        assert!(refused.to_string().contains("0001_init has no .down.sql"), "[{}] {refused}", t.name);

        std::fs::write(dir.path().join("0001_init.sql"), "CREATE TABLE notes (id BIGINT PRIMARY KEY);").expect("edit");
        let changed = migrations
            .run(&t.db)
            .await
            .expect_err("an applied file changed");
        assert!(
            changed
                .to_string()
                .contains("never edit an applied migration"),
            "[{}] {changed}",
            t.name
        );
        t
    })
    .await;
}

#[tokio::test]
async fn a_missing_folder_is_an_error_not_an_empty_list() {
    each_backend(ddl, |t| async move {
        let error = Migrations::new("no/such/folder")
            .status(&t.db)
            .await
            .expect_err("missing folder");
        assert!(error.to_string().contains("no folder no/such/folder"), "[{}] {error}", t.name);
        t
    })
    .await;
}
