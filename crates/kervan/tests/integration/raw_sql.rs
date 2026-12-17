//! `ctx.db.raw` / `raw_execute`: SQL written in code, values bound as `$N`, rows decoded by the
//! types the database reports. On both backends.

use crate::common::each_backend;
use crate::common::schema::ddl;
use kervan::Db;
use serde_json::json;

#[tokio::test]
async fn joins_and_group_by_with_bound_values() {
    each_backend(ddl, |t| async move {
        let db = Db::new(t.db.clone());
        let inserted = db
            .raw_execute(
                "INSERT INTO users (email, name, age) VALUES ($1, $2, $3), ($4, $5, $6)",
                [json!("a@b.co"), json!("Ada"), json!(36), json!("g@h.co"), json!("Grace"), json!(null)],
            )
            .await
            .expect("insert");
        assert_eq!(inserted, 2, "[{}]", t.name);
        db.raw_execute(
            "INSERT INTO posts (title, user_id) SELECT $1, id FROM users WHERE name = $2",
            [json!("Notes"), json!("Ada")],
        )
        .await
        .expect("insert post");

        let rows = db
            .raw(
                "SELECT u.name, COUNT(p.id) AS posts, u.age FROM users u \
                 LEFT JOIN posts p ON p.user_id = u.id WHERE u.name <> $1 OR u.age IS NULL \
                 GROUP BY u.id, u.name, u.age ORDER BY u.name",
                [json!("nobody")],
            )
            .await
            .expect("select");
        let got: Vec<_> = rows.iter().map(|r| r.as_map().clone()).collect();
        assert_eq!(
            json!(got),
            json!([
                { "name": "Ada", "posts": 1, "age": 36 },
                { "name": "Grace", "posts": 0, "age": null },
            ]),
            "[{}]",
            t.name
        );

        // A client-looking value stays a value: it is bound, never spliced into the SQL.
        let none = db
            .raw("SELECT id FROM users WHERE name = $1", [json!("x' OR '1'='1")])
            .await
            .expect("bound");
        assert!(none.is_empty(), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn wrong_param_count_and_question_marks_never_run() {
    let db = Db::lazy_for_tests();
    let few = db
        .raw("SELECT * FROM users WHERE id = $1 AND name = $2", [json!(1)])
        .await;
    assert!(few.is_err_and(|e| { e.to_string().contains("highest placeholder") }));
    let question = db.raw("SELECT * FROM users WHERE id = ?", []).await;
    assert!(question.is_err_and(|e| e.to_string().contains("write $1")));
    let object = db.raw("SELECT $1", [json!({ "a": 1 })]).await;
    assert!(object.is_err_and(|e| e.to_string().contains("not bound")));
}

/// A value that looks like SQL stays a value: it is bound, never written into the text.
#[tokio::test]
async fn values_that_look_like_sql_are_only_data() {
    each_backend(ddl, |t| async move {
        let db = Db::new(t.db.clone());
        let evil = "x'); DELETE FROM users; -- \\' \" ` $1 ?";
        db.raw_execute("INSERT INTO users (email, name) VALUES ($1, $2)", [json!("e@x.io"), json!(evil)])
            .await
            .expect("insert");
        let rows = db
            .raw("SELECT name FROM users WHERE name = $1", [json!(evil)])
            .await
            .expect("select");
        assert_eq!(rows.len(), 1, "[{}]", t.name);
        assert_eq!(rows[0].get_named("name"), Some(&json!(evil)), "[{}]", t.name);
        assert_eq!(t.count("users").await, 1);
        t
    })
    .await;
}

/// MySQL: one statement per call (the prepared protocol refuses more), and no `LOAD DATA LOCAL`
/// (the client never offers local files to the server).
#[tokio::test]
async fn mysql_runs_one_statement_and_reads_no_local_files() {
    each_backend(ddl, |t| async move {
        if !t.is_mysql() {
            return t;
        }
        let db = Db::new(t.db.clone());
        db.raw_execute("INSERT INTO users (email, name) VALUES ($1, $2)", [json!("a@b.co"), json!("Ada")])
            .await
            .expect("insert");
        let two = db.raw_execute("SELECT 1; DELETE FROM users", []).await;
        assert!(two.is_err(), "two statements must not run: {two:?}");
        let local = db
            .raw_execute("LOAD DATA LOCAL INFILE '/etc/passwd' INTO TABLE notes", [])
            .await;
        assert!(local.is_err(), "LOAD DATA LOCAL must not run: {local:?}");
        assert_eq!(t.count("users").await, 1);
        assert_eq!(t.count("notes").await, 0);
        t
    })
    .await;
}
