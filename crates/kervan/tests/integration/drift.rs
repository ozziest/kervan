//! A database that does not match the generated schema is an error, never silently wrong JSON.

use crate::common::each_backend;
use crate::common::schema::users;
use kervan::prelude::*;

/// `age` is declared as text in the database, but the generated schema says Integer.
fn drifted_ddl(backend: &str) -> String {
    let (id, ts) = if backend == "postgres" {
        ("BIGSERIAL PRIMARY KEY", "TIMESTAMPTZ")
    } else if backend == "mysql" {
        ("BIGINT AUTO_INCREMENT PRIMARY KEY", "DATETIME(6)")
    } else {
        ("INTEGER PRIMARY KEY", "TIMESTAMP")
    };
    format!(
        "CREATE TABLE users (id {id}, email VARCHAR(255) NOT NULL, name VARCHAR(50) NOT NULL, age TEXT, created_at {ts}, updated_at {ts});
         INSERT INTO users (email, name, age) VALUES ('a@b.co', 'Ada', 'thirty')"
    )
}

#[tokio::test]
async fn type_drift_is_a_500() {
    each_backend(drifted_ddl, |t| async move {
        let app = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api");
            let resource = api.resource("users", &users::TABLE);
            resource.show();
            api.build().expect("build")
        };
        let r = app.test_client().get("/api/users/1").await;
        assert_eq!((r.status, r.body["code"].as_str()), (500, Some("internal")), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn drift_message_names_the_fix() {
    each_backend(drifted_ddl, |t| async move {
        let err = Db::new(t.db.clone())
            .first(&SelectQuery::new(&users::TABLE))
            .await
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("schema drift: users.age is Integer in the generated schema"), "[{}] {err}", t.name);
        assert!(err.contains("fix: run `kervan schema pull`"), "{err}");
        t
    })
    .await;
}
