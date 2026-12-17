//! `Resource::version`: ETag, If-None-Match → 304, If-Match → 412 / 428, on every backend.

use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

use crate::common::{TestDb, each_backend};

const SECRET: &str = "0123456789abcdef0123456789abcdef";

mod docs {
    use kervan::prelude::*;

    pub const TABLE: Table = Table::new("docs", ID, &[ID, TITLE, CREATED_AT, UPDATED_AT]);
    pub const ID: Column = Column::new("docs", "id", ColumnType::BigInt);
    pub const TITLE: Column = Column::new("docs", "title", ColumnType::Text);
    pub const CREATED_AT: Column = Column::new("docs", "created_at", ColumnType::Timestamp);
    pub const UPDATED_AT: Column = Column::new("docs", "updated_at", ColumnType::Timestamp);
}

mod counted {
    use kervan::prelude::*;

    pub const TABLE: Table = Table::new("counted", ID, &[ID, TITLE, VERSION]);
    pub const ID: Column = Column::new("counted", "id", ColumnType::BigInt);
    pub const TITLE: Column = Column::new("counted", "title", ColumnType::Text);
    pub const VERSION: Column = Column::new("counted", "version", ColumnType::BigInt);
}

fn ddl(backend: &str) -> String {
    let (id, ts) = match backend {
        "postgres" => ("BIGSERIAL PRIMARY KEY", "TIMESTAMPTZ"),
        "mysql" => ("BIGINT AUTO_INCREMENT PRIMARY KEY", "DATETIME(6)"),
        _ => ("INTEGER PRIMARY KEY AUTOINCREMENT", "TIMESTAMP"),
    };
    format!(
        "CREATE TABLE docs (id {id}, title TEXT NOT NULL, created_at {ts} NOT NULL, updated_at {ts} NOT NULL);
         CREATE TABLE counted (id {id}, title TEXT NOT NULL, version BIGINT NOT NULL DEFAULT 1)"
    )
}

fn app(t: &TestDb, required: bool) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api").etag_secret(SECRET);
    let d = api.resource("docs", &docs::TABLE);
    d.version(docs::UPDATED_AT);
    if required {
        d.require_if_match();
    }
    d.insert()
        .fillable([docs::TITLE])
        .timestamps(docs::CREATED_AT, docs::UPDATED_AT);
    d.show();
    d.update().fillable([docs::TITLE]).touch(docs::UPDATED_AT);
    d.patch().fillable([docs::TITLE]).touch(docs::UPDATED_AT);
    d.delete();
    let c = api.resource("counted", &counted::TABLE);
    c.version(counted::VERSION);
    c.insert().fillable([counted::TITLE]);
    c.show();
    c.patch().fillable([counted::TITLE]);
    c.delete();
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn etag_304_and_lost_update_protection() {
    each_backend(ddl, |t| async move {
        let client = app(&t, false);
        let created = client.post("/api/docs", json!({ "title": "a" })).await;
        assert_eq!(created.status, 201, "[{}] {}", t.name, created.text);
        let id = created.body["id"].as_i64().unwrap_or_default();
        let path = format!("/api/docs/{id}");
        let etag = created.header("etag").expect("insert answers with an ETag");
        assert!(etag.starts_with('"') && etag.len() == 34, "[{}] {etag}", t.name);

        let read = client.get(&path).await;
        assert_eq!(read.header("etag").as_deref(), Some(etag.as_str()), "[{}] show and insert agree", t.name);
        let cached = client.with_header("if-none-match", &etag).get(&path).await;
        assert_eq!(cached.status, 304, "[{}]", t.name);
        assert!(cached.text.is_empty());
        assert_eq!(cached.header("etag").as_deref(), Some(etag.as_str()));
        let weak = client
            .with_header("if-none-match", &format!("W/{etag}"))
            .get(&path)
            .await;
        assert_eq!(weak.status, 304, "[{}] weak comparison", t.name);

        // Two clients read the same version; the first write wins, the second gets 412.
        let first = client
            .with_header("if-match", &etag)
            .patch(&path, json!({ "title": "b" }))
            .await;
        assert_eq!(first.status, 200, "[{}] {}", t.name, first.text);
        let new_etag = first.header("etag").expect("patch answers with an ETag");
        assert_ne!(new_etag, etag, "[{}] the version moved", t.name);
        let second = client
            .with_header("if-match", &etag)
            .put(&path, json!({ "title": "c" }))
            .await;
        assert_eq!(second.status, 412, "[{}] {}", t.name, second.text);
        assert_eq!(second.body["code"], "precondition.failed");
        assert_eq!(client.get(&path).await.body["title"], "b", "[{}] not overwritten", t.name);
        assert_eq!(
            client
                .with_header("if-none-match", &etag)
                .get(&path)
                .await
                .status,
            200,
            "[{}]",
            t.name
        );

        // A weak tag never matches If-Match; `*` does when the row exists; no header: not conditional.
        let weak = client
            .with_header("if-match", &format!("W/{new_etag}"))
            .patch(&path, json!({ "title": "d" }))
            .await;
        assert_eq!(weak.status, 412, "[{}]", t.name);
        assert_eq!(
            client
                .with_header("if-match", "*")
                .patch(&path, json!({ "title": "d" }))
                .await
                .status,
            200
        );
        let plain = client.patch(&path, json!({ "title": "e" })).await;
        assert_eq!(plain.status, 200, "[{}]", t.name);

        let stale = client
            .with_header("if-match", &new_etag)
            .delete(&path)
            .await;
        assert_eq!(stale.status, 412, "[{}] delete with an old ETag", t.name);
        let current = client.get(&path).await.header("etag").unwrap_or_default();
        assert_eq!(
            client
                .with_header("if-match", &format!("\"x\", {current}"))
                .delete(&path)
                .await
                .status,
            204
        );
        t
    })
    .await;
}

#[tokio::test]
async fn integer_version_counts_up() {
    each_backend(ddl, |t| async move {
        let client = app(&t, false);
        let created = client.post("/api/counted", json!({ "title": "a" })).await;
        assert_eq!(created.body["version"], 1, "[{}] {}", t.name, created.text);
        let path = format!("/api/counted/{}", created.body["id"]);
        let etag = created.header("etag").unwrap_or_default();
        let patched = client
            .with_header("if-match", &etag)
            .patch(&path, json!({ "title": "b" }))
            .await;
        assert_eq!(patched.body["version"], 2, "[{}] {}", t.name, patched.text);
        let again = client.patch(&path, json!({ "title": "c" })).await;
        assert_eq!(again.body["version"], 3, "[{}]", t.name);
        assert_eq!(
            client
                .with_header("if-match", &etag)
                .patch(&path, json!({ "title": "x" }))
                .await
                .status,
            412
        );
        t
    })
    .await;
}

#[tokio::test]
async fn require_if_match_answers_428() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        let created = client.post("/api/docs", json!({ "title": "a" })).await;
        let path = format!("/api/docs/{}", created.body["id"]);
        let missing = client.patch(&path, json!({ "title": "b" })).await;
        assert_eq!(missing.status, 428, "[{}] {}", t.name, missing.text);
        assert_eq!(missing.body["code"], "precondition.required");
        assert_eq!(client.delete(&path).await.status, 428);
        let etag = created.header("etag").unwrap_or_default();
        assert_eq!(
            client
                .with_header("if-match", &etag)
                .patch(&path, json!({ "title": "b" }))
                .await
                .status,
            200
        );
        t
    })
    .await;
}

#[tokio::test]
async fn openapi_documents_the_headers() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.etag_secret(SECRET).openapi("/openapi.json");
    let d = api.resource("docs", &docs::TABLE);
    d.version(docs::UPDATED_AT).require_if_match();
    d.show();
    d.patch().fillable([docs::TITLE]).touch(docs::UPDATED_AT);
    let doc = api
        .build()
        .expect("build")
        .test_client()
        .get("/openapi.json")
        .await
        .body;
    let show = &doc["paths"]["/docs/{id}"]["get"];
    assert!(show["responses"]["304"].is_object(), "{show}");
    assert!(show["responses"]["200"]["headers"]["ETag"].is_object());
    let patch = &doc["paths"]["/docs/{id}"]["patch"];
    assert!(patch["responses"]["412"].is_object() && patch["responses"]["428"].is_object(), "{patch}");
    let if_match = patch["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == "If-Match");
    assert_eq!(if_match.map(|p| p["required"].clone()), Some(json!(true)));
}

#[tokio::test]
async fn build_checks() {
    let codes = |f: &dyn Fn(&mut Api<()>)| {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        f(&mut api);
        let mut codes = api.build().err().map(|e| e.codes()).unwrap_or_default();
        codes.sort_unstable();
        codes
    };
    // Nullable / wrong type column, no secret.
    assert_eq!(
        codes(&|api| {
            api.resource("docs", &docs::TABLE).version(docs::TITLE);
        }),
        ["KERVAN-E103", "KERVAN-E106"]
    );
    // Update without touch; integer version fillable; upsert with integer.
    assert_eq!(
        codes(&|api| {
            api.etag_secret(SECRET);
            let d = api.resource("docs", &docs::TABLE);
            d.version(docs::UPDATED_AT);
            d.update().fillable([docs::TITLE]);
            let c = api.resource("counted", &counted::TABLE);
            c.version(counted::VERSION);
            c.patch().fillable([counted::TITLE, counted::VERSION]);
            c.upsert()
                .conflict_on([counted::TITLE])
                .fillable([counted::TITLE]);
        }),
        ["KERVAN-E104", "KERVAN-E104", "KERVAN-E104"]
    );
    assert_eq!(
        codes(&|api| {
            api.resource("docs", &docs::TABLE).require_if_match();
        }),
        ["KERVAN-E105"]
    );
    assert_eq!(
        codes(&|api| {
            api.etag_secret("short");
            api.resource("docs", &docs::TABLE).version(docs::UPDATED_AT);
        }),
        ["KERVAN-E106"]
    );
}

#[tokio::test]
async fn bulk_patch_counts_an_integer_version_up_on_every_row() {
    each_backend(ddl, |t| async move {
        t.exec("INSERT INTO counted (title) VALUES ('a'); INSERT INTO counted (title) VALUES ('b')")
            .await;
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.etag_secret(SECRET);
        let counted = api.resource("counted", &counted::TABLE);
        counted.version(counted::VERSION);
        counted
            .bulk_patch()
            .max_items(10)
            .fillable([counted::TITLE]);
        counted.show();
        let client = api.build().expect("build").test_client();
        let before = client.get("/counted/1").await.header("etag");

        let r = client
            .patch("/counted/bulk", json!({ "ids": [1, 2], "set": { "title": "x" } }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["data"][0]["version"], 2, "{}", r.text);
        assert_eq!(r.body["data"][1]["version"], 2);
        assert_ne!(client.get("/counted/1").await.header("etag"), before, "the old ETag no longer matches");
        t
    })
    .await;
}

#[tokio::test]
async fn startup_refuses_bulk_writes_when_every_write_needs_if_match() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.etag_secret(SECRET);
    let counted = api.resource("counted", &counted::TABLE);
    counted.version(counted::VERSION).require_if_match();
    counted
        .bulk_insert()
        .max_items(5)
        .fillable([counted::TITLE]);
    counted.bulk_patch().max_items(5).fillable([counted::TITLE]);
    counted.bulk_delete().max_items(5);
    let errors = api.build().err().expect("build must fail");
    assert_eq!(errors.codes(), ["KERVAN-E108", "KERVAN-E108"], "{errors}");
}
