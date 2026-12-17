//! Date and time-of-day columns: PostgreSQL `DATE`/`TIME`, MySQL `DATE`/`TIME(6)`, SQLite
//! `DATE`/`TIME` stored as fixed-width text. Every backend writes, reads, filters and sorts them
//! the same way, and refuses the same values.

use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

mod shifts {
    use kervan::schema::{Column, ColumnType, Table};

    pub const TABLE: Table = Table::new("shifts", ID, &[ID, DAY, STARTS, ENDS, NOTE]);

    pub const ID: Column = Column::new("shifts", "id", ColumnType::BigInt);
    pub const DAY: Column = Column::new("shifts", "day", ColumnType::Date);
    pub const STARTS: Column = Column::new("shifts", "starts", ColumnType::Time);
    pub const ENDS: Column = Column::new("shifts", "ends", ColumnType::Time).nullable();
    pub const NOTE: Column = Column::new("shifts", "note", ColumnType::Text).nullable();
}

fn ddl(backend: &str) -> String {
    match backend {
        "postgres" => "CREATE TABLE shifts (id BIGSERIAL PRIMARY KEY, day DATE NOT NULL, starts TIME NOT NULL, ends TIME, note TEXT)",
        "mysql" => "CREATE TABLE shifts (id BIGINT AUTO_INCREMENT PRIMARY KEY, day DATE NOT NULL, starts TIME(6) NOT NULL, ends TIME(6), note TEXT)",
        _ => "CREATE TABLE shifts (id INTEGER PRIMARY KEY AUTOINCREMENT, day DATE NOT NULL, starts TIME NOT NULL, ends TIME, note TEXT)",
    }
    .to_string()
}

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let shifts = api.resource("shifts", &shifts::TABLE);
    shifts
        .insert()
        .fillable([shifts::DAY, shifts::STARTS, shifts::ENDS]);
    shifts
        .patch()
        .fillable([shifts::DAY, shifts::STARTS, shifts::ENDS]);
    shifts.show();
    shifts
        .paginate(PerPage { default: 10, min: 1, max: 10 })
        .filter(shifts::DAY, [Op::Eq, Op::Gte, Op::Lt, Op::Between, Op::In])
        .filter(shifts::STARTS, [Op::Eq, Op::Gt, Op::Lte])
        .filter(shifts::ENDS, [Op::Null])
        .sortable([shifts::DAY, shifts::STARTS]);
    api.openapi("/openapi.json");
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn dates_and_times_round_trip_filter_and_sort() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post("/api/shifts", json!({ "day": "2026-01-02", "starts": "09:00", "ends": "17:30:15.5" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(
            (&r.body["day"], &r.body["starts"], &r.body["ends"]),
            (&json!("2026-01-02"), &json!("09:00:00.000000"), &json!("17:30:15.500000")),
            "[{}]",
            t.name
        );
        for (day, starts) in [("1000-01-01", "00:00:00"), ("9999-12-31", "23:59:59.999999"), ("2026-01-10", "13:05")] {
            let r = client
                .post("/api/shifts", json!({ "day": day, "starts": starts }))
                .await;
            assert_eq!(r.status, 201, "[{}] {day} {starts}: {}", t.name, r.text);
        }
        let r = client.get("/api/shifts/3").await;
        assert_eq!(
            (&r.body["day"], &r.body["starts"], &r.body["ends"]),
            (&json!("9999-12-31"), &json!("23:59:59.999999"), &json!(null)),
            "[{}] {}",
            t.name,
            r.text
        );

        let q = |filter: &str| format!("/api/shifts?q={}", crate::query::urlencode(filter));
        let total = |r: &kervan::testing::TestResponse| r.body["pagination"]["total"].clone();
        let r = client.get(&q(r#"{"day":"2026-01-02"}"#)).await;
        assert_eq!(total(&r), 1, "[{}] {}", t.name, r.text);
        let r = client.get(&q(r#"{"day.$gte":"2026-01-01"}"#)).await;
        assert_eq!(total(&r), 3, "[{}] {}", t.name, r.text);
        let r = client
            .get(&q(r#"{"day.$between":["2026-01-01","2026-12-31"]}"#))
            .await;
        assert_eq!(total(&r), 2, "[{}] {}", t.name, r.text);
        let r = client.get(&q(r#"{"starts.$gt":"09:00"}"#)).await;
        assert_eq!(total(&r), 2, "[{}] {}", t.name, r.text);
        let r = client.get(&q(r#"{"starts.$lte":"09:00:00.000000"}"#)).await;
        assert_eq!(total(&r), 2, "[{}] {}", t.name, r.text);
        let r = client.get(&q(r#"{"ends":null}"#)).await;
        assert_eq!(total(&r), 3, "[{}] {}", t.name, r.text);

        let r = client.get("/api/shifts?sort=-day").await;
        let days: Vec<_> = r.body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s["day"].clone())
            .collect();
        assert_eq!(
            days,
            [json!("9999-12-31"), json!("2026-01-10"), json!("2026-01-02"), json!("1000-01-01")],
            "[{}]",
            t.name
        );
        let r = client.get("/api/shifts?sort=starts").await;
        let starts: Vec<_> = r.body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s["starts"].clone())
            .collect();
        assert_eq!(
            starts,
            [json!("00:00:00.000000"), json!("09:00:00.000000"), json!("13:05:00.000000"), json!("23:59:59.999999")],
            "[{}]",
            t.name
        );
        t
    })
    .await;
}

#[tokio::test]
async fn the_same_values_are_refused_everywhere() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        for day in ["0999-12-31", "2026-02-30", "2026-1-2", "2026-01-02T00:00:00Z", "10000-01-01"] {
            let r = client
                .post("/api/shifts", json!({ "day": day, "starts": "09:00" }))
                .await;
            assert_eq!(r.status, 400, "[{}] {day}: {}", t.name, r.text);
        }
        for starts in ["24:00", "23:59:60", "9:00", "09:00:00.1234567", "09:00+03:00", "838:59:59"] {
            let r = client
                .post("/api/shifts", json!({ "day": "2026-01-02", "starts": starts }))
                .await;
            assert_eq!(r.status, 400, "[{}] {starts}: {}", t.name, r.text);
        }
        let r = client
            .post("/api/shifts", json!({ "day": 20260102, "starts": "09:00" }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(t.count("shifts").await, 0, "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_stored_time_outside_one_day_is_drift_not_a_wrong_answer() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let bad = if t.is_mysql() {
            // MySQL's TIME is a duration: it stores 30 hours.
            "INSERT INTO shifts (day, starts) VALUES ('2026-01-02', '30:00:00')"
        } else if t.is_postgres() {
            "INSERT INTO shifts (day, starts) VALUES ('0500-01-02', '10:00:00')"
        } else {
            "INSERT INTO shifts (day, starts) VALUES ('2026-01-02', '9am')"
        };
        t.exec(bad).await;
        let r = client.get("/api/shifts/1").await;
        assert_eq!(r.status, 500, "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn openapi_describes_dates_and_times() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let doc = client.get("/api/openapi.json").await.body;
        let text = doc.to_string();
        assert!(text.contains(r#""format":"date""#), "[{}]", t.name);
        assert!(text.contains(r#"\\.[0-9]{6}$"#), "[{}] output time pattern", t.name);
        assert!(text.contains(r#"(\\.[0-9]{1,6})?)?$"#), "[{}] input time pattern", t.name);
        t
    })
    .await;
}

const INDEX: SearchIndex = SearchIndex::new("shifts", &shifts::TABLE)
    .fields(&[shifts::NOTE])
    .keys(&[shifts::DAY, shifts::STARTS]);

fn search_app(t: &TestDb, engine: std::sync::Arc<dyn kervan::search::SearchEngine>) -> kervan::BuiltApp<()> {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api").search_engine_shared(engine);
    let shifts = api.resource("shifts", &shifts::TABLE);
    shifts
        .insert()
        .fillable([shifts::DAY, shifts::STARTS, shifts::NOTE])
        .sync_search(&INDEX);
    shifts
        .search(&INDEX, PerPage { default: 10, min: 1, max: 10 })
        .filter(shifts::DAY, Ops::COMPARE)
        .filter(shifts::DAY, Ops::SET)
        .filter(shifts::DAY, Ops::RANGE)
        .filter(shifts::STARTS, Ops::COMPARE)
        .sortable([shifts::DAY, shifts::STARTS]);
    api.build().expect("build")
}

/// The engine filters and sorts dates and times as the database does.
async fn search_flow(t: &TestDb, app: kervan::BuiltApp<()>) {
    app.ensure_search_indexes().await.expect("create the index");
    assert_eq!(app.check_search_indexes().await.expect("check"), Vec::<String>::new(), "[{}]", t.name);
    let client = app.test_client();
    for (day, starts) in [("2026-01-02", "09:00"), ("2026-03-01", "13:30:00.5"), ("1999-12-31", "23:59:59.999999")] {
        let r = client
            .post("/api/shifts", json!({ "day": day, "starts": starts, "note": "night shift" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
    }
    app.search_settled().await;
    let search = |filter: &str, sort: &str| {
        format!("/api/shifts/search?text=shift&q={}&sort={sort}", crate::query::urlencode(filter))
    };
    let days = |body: &serde_json::Value| -> Vec<String> {
        body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["day"].as_str().map(String::from))
            .collect()
    };
    let r = client
        .get(&search(r#"{"day.$gte":"2000-01-01"}"#, "day"))
        .await;
    assert_eq!(days(&r.body), ["2026-01-02", "2026-03-01"], "[{}] {}", t.name, r.text);
    let r = client
        .get(&search(r#"{"day.$between":["1999-12-31","2026-01-02"]}"#, "-day"))
        .await;
    assert_eq!(days(&r.body), ["2026-01-02", "1999-12-31"], "[{}] {}", t.name, r.text);
    let r = client
        .get(&search(r#"{"day.$in":["2026-03-01"]}"#, "day"))
        .await;
    assert_eq!(days(&r.body), ["2026-03-01"], "[{}] {}", t.name, r.text);
    let r = client
        .get(&search(r#"{"starts.$gt":"13:30"}"#, "starts"))
        .await;
    assert_eq!(days(&r.body), ["2026-03-01", "1999-12-31"], "[{}] {}", t.name, r.text);
    let r = client
        .get(&search(r#"{"starts.$lt":"9:00"}"#, "starts"))
        .await;
    assert_eq!(r.status, 400, "[{}] a time the API refuses is refused here too: {}", t.name, r.text);
}

#[tokio::test]
async fn search_filters_and_sorts_dates_and_times_in_memory() {
    each_backend(ddl, |t| async move {
        let app = search_app(&t, std::sync::Arc::new(kervan::search::MemoryEngine::new()));
        search_flow(&t, app).await;
        t
    })
    .await;
}

#[cfg(feature = "opensearch")]
#[tokio::test]
async fn search_filters_and_sorts_dates_and_times_on_opensearch() {
    each_backend(ddl, |t| async move {
        let url = std::env::var("KERVAN_TEST_OPENSEARCH_URL").expect(
            "set KERVAN_TEST_OPENSEARCH_URL (e.g. http://127.0.0.1:9200) to run the `opensearch` feature tests",
        );
        let engine = kervan::search::OpenSearch::connect(&url)
            .expect("OpenSearch URL")
            .index_prefix(&format!("kervan-test-{}", uuid::Uuid::new_v4()))
            .wait_for_refresh();
        let app = search_app(&t, std::sync::Arc::new(engine));
        search_flow(&t, app).await;
        t
    })
    .await;
}
