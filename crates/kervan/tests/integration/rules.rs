//! The extra validation rules over HTTP, and their build check. On both backends.

use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, codes, each_backend, messages};
use kervan::prelude::*;
use kervan::rules::{alpha_dash, different, not_in, regex, required};
use kervan::testing::TestClient;
use serde_json::json;

fn app(t: &TestDb) -> TestClient {
    let rules = Rules::new()
        .field(users::NAME, [required(), alpha_dash(), not_in(["admin", "root"]), different(users::EMAIL)])
        .field(users::EMAIL, [required(), regex(r"^[^@\s]+@example\.com$")]);
    {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.languages(["en", "tr"], "en").translate(|_, _, _| None);
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::EMAIL, users::NAME])
            .validation(rules);
        api.build().expect("build").test_client()
    }
}

#[tokio::test]
async fn extra_rules_run_with_the_others() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post("/api/users", json!({ "email": "ada@other.io", "name": "root user" }))
            .await;
        assert_eq!(
            messages(&r.body),
            json!({
                "name": ["The name field may only contain letters, numbers, dashes and underscores."],
                "email": ["The email format is invalid."],
            }),
            "[{}]",
            t.name
        );
        let r = client
            .with_header("accept-language", "tr")
            .post("/api/users", json!({ "email": "a@example.com", "name": "root" }))
            .await;
        assert_eq!(codes(&r.body), json!({ "name": ["not_in"] }), "[{}]", t.name);
        assert_eq!(
            r.body["errors"]["name"][0]["message"], "The selected name is invalid.",
            "[{}] the hook says None",
            t.name
        );
        let r = client
            .post("/api/users", json!({ "email": "ada_1@example.com", "name": "ada_1" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn a_broken_rule_stops_the_build() {
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::NAME])
            .validation(Rules::new().field(users::NAME, [regex("(unclosed"), different(posts::TITLE)]));
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(codes, ["KERVAN-E004", "KERVAN-E010"], "{errors}");
    assert!(
        errors
            .to_string()
            .contains("cannot work: the pattern does not compile"),
        "{errors}"
    );
}
