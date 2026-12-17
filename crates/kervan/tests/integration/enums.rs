//! Enum columns: PostgreSQL `CREATE TYPE .. AS ENUM`, MySQL `ENUM(..)`, and on SQLite a text
//! column with a CHECK. Values are compared exactly, filters bind them, OpenAPI lists them.

use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

mod moods {
    use kervan::schema::{Column, ColumnType, EnumType, Table};

    const MOOD: ColumnType =
        ColumnType::Enum(&EnumType { type_name: "mood", values: &["happy", "sad", "it's \"ok\""] });

    pub const TABLE: Table = Table::new("moods", ID, &[ID, NOW, BEFORE]);

    pub const ID: Column = Column::new("moods", "id", ColumnType::BigInt);
    pub const NOW: Column = Column::new("moods", "now", MOOD);
    pub const BEFORE: Column = Column::new("moods", "before", MOOD).nullable();
}

fn ddl(backend: &str) -> String {
    let values = r#"'happy', 'sad', 'it''s "ok"'"#;
    match backend {
        "postgres" => format!(
            "CREATE TYPE mood AS ENUM ({values});
             CREATE TABLE moods (id BIGSERIAL PRIMARY KEY, now mood NOT NULL, before mood)"
        ),
        "mysql" => format!(
            "CREATE TABLE moods (id BIGINT AUTO_INCREMENT PRIMARY KEY, now ENUM({values}) NOT NULL, `before` ENUM({values}))"
        ),
        _ => format!(
            "CREATE TABLE moods (id INTEGER PRIMARY KEY AUTOINCREMENT,
                 now TEXT NOT NULL CHECK (now IN ({values})),
                 before TEXT CHECK (before IN ({values})))"
        ),
    }
}

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let moods = api.resource("moods", &moods::TABLE);
    moods.insert().fillable([moods::NOW, moods::BEFORE]);
    moods.patch().fillable([moods::NOW, moods::BEFORE]);
    moods
        .paginate(PerPage { default: 10, min: 1, max: 10 })
        .filter(moods::NOW, [Op::Eq, Op::In])
        .filter(moods::BEFORE, [Op::Eq, Op::Null]);
    api.openapi("/openapi.json");
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn enum_values_are_written_read_and_filtered() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client.post("/api/moods", json!({ "now": "happy" })).await;
        assert_eq!((r.status, &r.body["now"]), (201, &json!("happy")), "[{}] {}", t.name, r.text);
        assert_eq!(r.body["before"], json!(null));
        let r = client
            .post("/api/moods", json!({ "now": "it's \"ok\"", "before": "sad" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let r = client
            .patch("/api/moods/1", json!({ "before": "sad" }))
            .await;
        assert_eq!((r.status, &r.body["before"]), (200, &json!("sad")), "[{}] {}", t.name, r.text);

        let q = |filter: &str| format!("/api/moods?q={}", crate::query::urlencode(filter));
        let r = client.get(&q(r#"{"now":"it's \"ok\""}"#)).await;
        assert_eq!(r.body["pagination"]["total"], 1, "[{}] {}", t.name, r.text);
        let r = client.get(&q(r#"{"now.$in":["happy","sad"]}"#)).await;
        assert_eq!(r.body["pagination"]["total"], 1, "[{}] {}", t.name, r.text);
        let r = client.get(&q(r#"{"before":"sad"}"#)).await;
        assert_eq!(r.body["pagination"]["total"], 2, "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn other_values_and_other_cases_are_400() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        for bad in [json!("HAPPY"), json!("angry"), json!(1), json!("")] {
            let r = client.post("/api/moods", json!({ "now": bad })).await;
            assert_eq!(r.status, 400, "[{}] {bad}: {}", t.name, r.text);
            assert_eq!(
                (&r.body["errors"]["now"][0]["code"], &r.body["errors"]["now"][0]["message"]),
                (&json!("type.enum"), &json!("The now must be one of: happy, sad, it's \"ok\".")),
                "[{}]",
                t.name
            );
        }
        let r = client
            .get(&format!("/api/moods?q={}", crate::query::urlencode(r#"{"now":"HAPPY"}"#)))
            .await;
        assert_eq!(r.status, 400, "[{}] a filter value is checked too: {}", t.name, r.text);
        assert_eq!(t.count("moods").await, 0);
        t
    })
    .await;
}

#[tokio::test]
async fn openapi_lists_the_values() {
    each_backend(ddl, |t| async move {
        let doc = app(&t).get("/api/openapi.json").await.body;
        let item = &doc["components"]["schemas"]["moods"]["properties"];
        assert_eq!(item["now"]["enum"], json!(["happy", "sad", "it's \"ok\""]), "[{}] {item}", t.name);
        assert_eq!(item["before"]["enum"], json!(["happy", "sad", "it's \"ok\"", null]));
        let body = &doc["components"]["schemas"]["moods.insert.body"]["properties"];
        assert_eq!(body["before"]["enum"], json!(["happy", "sad", "it's \"ok\"", null]));
        t
    })
    .await;
}
