//! Languages: Accept-Language, Content-Language, Vary, and messages: the code and params are the
//! same in every language; the message comes from the project's wording, the translation hook,
//! or Kervan's English. On every backend.

use crate::common::schema::relations::POST_AUTHOR;
use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::rules::{email, required};
use kervan::testing::TestClient;
use serde_json::{Map, Value, json};

/// Turkish for three codes; everything else stays English.
fn turkish(code: &str, params: &Map<String, Value>, language: &str) -> Option<String> {
    if language != "tr" {
        return None;
    }
    let field = params.get("field").and_then(Value::as_str).unwrap_or("");
    Some(match code {
        "validation" => "İstek geçersiz alanlar içeriyor.".to_string(),
        "required" => format!("{field} alanı zorunludur."),
        "item.not_found" => format!("Kayıt {} tablosunda bulunamadı.", params["table"].as_str()?),
        _ => return None,
    })
}

fn app(t: &TestDb) -> TestClient {
    let rules = Rules::new()
        .field(users::NAME, [required()])
        .field(users::EMAIL, [required(), email()])
        .message(
            users::EMAIL,
            "email",
            Messages::new()
                .en("Use a real address.")
                .language("tr", "Gerçek bir adres girin."),
        );
    {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.languages(["en", "tr"], "en");
        api.translate(turkish);
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::EMAIL, users::NAME, users::AGE])
            .validation(rules)
            .reject_unknown();
        resource.show();
        resource.delete();
        let resource = api.resource("posts", &posts::TABLE);
        resource
            .insert()
            .fillable([posts::TITLE, posts::USER_ID])
            .must_exist(POST_AUTHOR);
        api.build().expect("build").test_client()
    }
}

fn header<'a>(r: &'a kervan::testing::TestResponse, name: &str) -> Option<&'a str> {
    r.headers.get(name).and_then(|v| v.to_str().ok())
}

#[tokio::test]
async fn codes_stay_the_same_and_messages_follow_the_language() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let bad = json!({ "email": "nope", "age": "old" });
        let en = client.post("/api/users", bad.clone()).await;
        let tr = client
            .with_header("accept-language", "tr-TR, en;q=0.5")
            .post("/api/users", bad)
            .await;
        assert_eq!((en.status, tr.status), (400, 400), "[{}]", t.name);
        assert_eq!((header(&en, "content-language"), header(&tr, "content-language")), (Some("en"), Some("tr")));

        // The contract does not depend on the language.
        let codes = |body: &Value| {
            let mut out = vec![body["code"].clone()];
            for (field, list) in body["errors"].as_object().into_iter().flatten() {
                for m in list.as_array().into_iter().flatten() {
                    out.push(json!([field, m["code"], m["params"]]));
                }
            }
            out
        };
        assert_eq!(codes(&en.body), codes(&tr.body), "[{}]", t.name);
        assert_eq!(en.body["code"], "validation");
        assert_eq!(en.body["errors"]["age"][0]["code"], "type.integer");
        assert_eq!(en.body["errors"]["name"][0]["params"], json!({ "field": "name" }));

        // English: Kervan's text, and the project's wording for `email`.
        assert_eq!(en.body["message"], "The request has invalid fields.");
        assert_eq!(en.body["errors"]["name"][0]["message"], "The name field is required.");
        assert_eq!(en.body["errors"]["email"][0]["message"], "Use a real address.");
        // Turkish: the hook, the project's Turkish wording, English where the hook says None.
        assert_eq!(tr.body["message"], "İstek geçersiz alanlar içeriyor.");
        assert_eq!(tr.body["errors"]["name"][0]["message"], "name alanı zorunludur.");
        assert_eq!(tr.body["errors"]["email"][0]["message"], "Gerçek bir adres girin.");
        assert_eq!(tr.body["errors"]["age"][0]["message"], "The age must be an integer.");

        // System errors go through the same hook.
        let r = client
            .with_header("accept-language", "tr")
            .get("/api/users/99")
            .await;
        assert_eq!(
            (r.status, &r.body),
            (404, &json!({ "code": "item.not_found", "message": "Kayıt users tablosunda bulunamadı.", "params": { "table": "users" } }))
        );
        t
    })
    .await;
}

#[tokio::test]
async fn a_message_never_repeats_what_the_client_sent() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post("/api/posts", json!({ "title": "x", "user_id": 987654 }))
            .await;
        assert_eq!(r.body["errors"]["user_id"][0]["code"], "reference", "[{}]", t.name);
        assert!(!r.body.to_string().contains("987654"), "[{}] {}", t.name, r.body);

        let r = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada", "<script>": 1 }))
            .await;
        assert_eq!(
            r.body["errors"]["<script>"][0],
            json!({ "code": "not_allowed", "params": {}, "message": "This field is not allowed." })
        );
        t
    })
    .await;
}

#[tokio::test]
async fn every_json_response_says_its_language() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await;
        assert_eq!((r.status, header(&r, "content-language")), (201, Some("en")), "[{}]", t.name);
        assert_eq!(header(&r, "vary"), Some("Accept-Language"), "[{}] two languages", t.name);
        let r = client.delete("/api/users/1").await;
        assert_eq!((r.status, header(&r, "content-language")), (204, None), "[{}] no body, no language", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_languages_it_cannot_translate() {
    let build = |supported: &'static [&'static str], default: &'static str| {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.languages(supported.iter().copied(), default);
        api.build().err().expect("build must fail")
    };
    let errors = build(&["en", "fr"], "en");
    assert_eq!(errors.codes(), ["KERVAN-E060"], "{errors}");
    assert!(
        errors
            .to_string()
            .contains("`fr` listed, but Kervan writes its messages in English only."),
        "{errors}"
    );
    let errors = build(&["en-GB"], "en");
    assert_eq!(errors.codes(), ["KERVAN-E060"], "{errors}");
    assert!(
        errors
            .to_string()
            .contains("languages: the default `en` is not in the supported list."),
        "{errors}"
    );

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.languages(["en", "fr"], "en").translate(|_, _, _| None);
    assert!(api.build().is_ok(), "a hook makes other languages fine");
}
