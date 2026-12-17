//! `cursor_paginate`: keyset pages forward and backward, ties broken by the primary key,
//! nullable order columns (NULLs last), `?sort=`, rows inserted while a client scrolls, signed
//! cursors, and `paginate(..).without_total()`. On every backend.

use std::cmp::Reverse;

use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::{Value, json};

mod items {
    use kervan::schema::{Column, ColumnType, Table};

    pub const TABLE: Table = Table::new("items", ID, &[ID, SCORE, PUBLISHED_AT, TITLE, DATA]);

    pub const ID: Column = Column::new("items", "id", ColumnType::BigInt);
    pub const SCORE: Column = Column::new("items", "score", ColumnType::Integer);
    pub const PUBLISHED_AT: Column = Column::new("items", "published_at", ColumnType::Timestamp).nullable();
    pub const TITLE: Column = Column::new("items", "title", ColumnType::Text);
    pub const DATA: Column = Column::new("items", "data", ColumnType::Json).nullable();
}

const SECRET: &str = "0123456789abcdef0123456789abcdef-test";
const PER_PAGE: PerPage = PerPage { default: 3, min: 1, max: 50 };

fn ddl(backend: &str) -> String {
    match backend {
        "postgres" => "CREATE TABLE items (id BIGSERIAL PRIMARY KEY, score INT NOT NULL, published_at TIMESTAMPTZ, title TEXT NOT NULL, data JSONB)",
        "mysql" => "CREATE TABLE items (id BIGINT AUTO_INCREMENT PRIMARY KEY, score INT NOT NULL, published_at DATETIME(6), title TEXT NOT NULL, data JSON)",
        _ => "CREATE TABLE items (id INTEGER PRIMARY KEY AUTOINCREMENT, score INT NOT NULL, published_at TIMESTAMP, title TEXT NOT NULL, data TEXT)",
    }
    .to_string()
}

fn app(t: &TestDb, secret: &str) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    api.cursor_secret(secret);
    let items = api.resource("items", &items::TABLE);
    items
        .insert()
        .fillable([items::SCORE, items::PUBLISHED_AT, items::TITLE]);
    items
        .cursor_paginate(PER_PAGE)
        .order([desc(items::SCORE)])
        .sortable([items::PUBLISHED_AT, items::TITLE])
        .filter(items::SCORE, [Op::Gte])
        .fields([items::ID, items::TITLE]);
    let counted = api.resource("counted", &items::TABLE);
    counted.paginate(PER_PAGE).without_total();
    api.openapi("/openapi.json");
    api.build().expect("build").test_client()
}

/// 13 rows: scores with ties, some `published_at` NULL, some dates shared.
fn rows() -> Vec<(i64, i64, Option<String>)> {
    (1..=13)
        .map(|i| {
            let at = (i % 3 != 0).then(|| format!("2026-01-{:02}T00:00:00.000000Z", (i * 7) % 11 + 1));
            (i, i % 4, at)
        })
        .collect()
}

async fn seed(client: &TestClient) {
    for (i, score, at) in rows() {
        let r = client
            .post("/api/items", json!({ "score": score, "published_at": at, "title": format!("t{i:02}") }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
}

fn ids(body: &Value) -> Vec<i64> {
    body["data"]
        .as_array()
        .expect("data")
        .iter()
        .map(|r| r["id"].as_i64().expect("id"))
        .collect()
}

/// Every id, following `next` from the first page.
async fn forward(client: &TestClient, t: &TestDb, query: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut r = client.get(&format!("/api/items?{query}")).await;
    assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
    assert_eq!(r.body["pagination"]["hasPrevious"], json!(false), "[{}] first page", t.name);
    assert_eq!(r.body["pagination"]["previous"], json!(null), "[{}] first page", t.name);
    loop {
        out.extend(ids(&r.body));
        let next = r.body["pagination"]["next"].clone();
        assert_eq!(next.is_string(), r.body["pagination"]["hasNext"] == json!(true), "[{}]", t.name);
        let Some(next) = next.as_str() else { break };
        r = client
            .get(&format!("/api/items?{query}&after={next}"))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["pagination"]["hasPrevious"], json!(true), "[{}]", t.name);
        assert!(out.len() < 100, "[{}] the pages never end", t.name);
    }
    out
}

/// Every id, following `previous` from the last page.
async fn backward(client: &TestClient, t: &TestDb, query: &str) -> Vec<i64> {
    let mut pages: Vec<Vec<i64>> = Vec::new();
    let mut r = client.get(&format!("/api/items?{query}&last=true")).await;
    assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
    assert_eq!(r.body["pagination"]["hasNext"], json!(false), "[{}] last page", t.name);
    loop {
        pages.push(ids(&r.body));
        let Some(previous) = r.body["pagination"]["previous"]
            .as_str()
            .map(str::to_string)
        else {
            break;
        };
        r = client
            .get(&format!("/api/items?{query}&before={previous}"))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["pagination"]["hasNext"], json!(true), "[{}]", t.name);
        assert!(pages.len() < 100, "[{}] the pages never end", t.name);
    }
    assert_eq!(r.body["pagination"]["hasPrevious"], json!(false), "[{}] first page", t.name);
    pages.into_iter().rev().flatten().collect()
}

#[tokio::test]
async fn walks_every_order_forward_and_backward() {
    each_backend(ddl, |t| async move {
        let client = app(&t, SECRET);
        seed(&client).await;
        let rows = rows();

        // Ties on score: the primary key decides, no row twice, none skipped.
        let mut expected = rows.clone();
        expected.sort_by_key(|(id, score, _)| (Reverse(*score), *id));
        let expected: Vec<i64> = expected.iter().map(|r| r.0).collect();
        assert_eq!(forward(&client, &t, "").await, expected, "[{}] -score, id", t.name);
        assert_eq!(backward(&client, &t, "").await, expected, "[{}] -score, id backward", t.name);
        assert_eq!(forward(&client, &t, "per_page=1").await, expected, "[{}] one per page", t.name);
        assert_eq!(forward(&client, &t, "per_page=13").await, expected, "[{}] one page", t.name);

        // A nullable column: NULLs last in both directions.
        let mut asc = rows.clone();
        asc.sort_by_key(|(id, _, at)| (at.is_none(), at.clone(), *id));
        let asc: Vec<i64> = asc.iter().map(|r| r.0).collect();
        assert_eq!(forward(&client, &t, "sort=published_at").await, asc, "[{}] published_at", t.name);
        assert_eq!(backward(&client, &t, "sort=published_at").await, asc, "[{}] published_at backward", t.name);
        let mut desc = rows.clone();
        desc.sort_by_key(|(id, _, at)| (at.is_none(), Reverse(at.clone()), *id));
        let desc: Vec<i64> = desc.iter().map(|r| r.0).collect();
        assert_eq!(forward(&client, &t, "sort=-published_at").await, desc, "[{}] -published_at", t.name);
        assert_eq!(backward(&client, &t, "sort=-published_at").await, desc, "[{}] -published_at backward", t.name);
        let mixed = "sort=-published_at,title&per_page=2";
        let mut both = rows.clone();
        both.sort_by_key(|(id, _, at)| (at.is_none(), Reverse(at.clone()), format!("t{id:02}")));
        let both: Vec<i64> = both.iter().map(|r| r.0).collect();
        assert_eq!(forward(&client, &t, mixed).await, both, "[{}] mixed directions", t.name);
        assert_eq!(backward(&client, &t, mixed).await, both, "[{}] mixed directions backward", t.name);

        // With a filter, and `fields` without the order column: the cursor still works.
        let mut high: Vec<(i64, i64, Option<String>)> = rows.iter().filter(|r| r.1 >= 2).cloned().collect();
        high.sort_by_key(|(id, score, _)| (Reverse(*score), *id));
        let high: Vec<i64> = high.iter().map(|r| r.0).collect();
        let q = "q=%7B%22score.%24gte%22%3A2%7D&fields=id,title";
        assert_eq!(forward(&client, &t, q).await, high, "[{}] filtered", t.name);
        assert_eq!(backward(&client, &t, q).await, high, "[{}] filtered backward", t.name);
        let r = client.get(&format!("/api/items?{q}")).await;
        assert_eq!(r.body["data"][0].as_object().map(|o| o.len()), Some(2), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn rows_inserted_while_scrolling_do_not_shift_pages() {
    each_backend(ddl, |t| async move {
        let client = app(&t, SECRET);
        seed(&client).await;
        let first = client.get("/api/items").await;
        let next = first.body["pagination"]["next"]
            .as_str()
            .expect("next")
            .to_string();
        // A new row at the top and one that sorts right after the cursor's row.
        for score in [9, 3] {
            let r = client
                .post("/api/items", json!({ "score": score, "title": "new" }))
                .await;
            assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        }
        let second = client.get(&format!("/api/items?after={next}")).await;
        let seen = ids(&first.body);
        let page = ids(&second.body);
        assert!(page.iter().all(|id| !seen.contains(id)), "[{}] a row came twice: {seen:?} {page:?}", t.name);
        assert!(!page.contains(&14), "[{}] the new top row is before the cursor", t.name);
        assert!(page.contains(&15), "[{}] the new row after the cursor is on the next page: {page:?}", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn refuses_bad_cursors_and_conflicting_parameters() {
    each_backend(ddl, |t| async move {
        let client = app(&t, SECRET);
        seed(&client).await;
        let first = client.get("/api/items").await;
        let next = first.body["pagination"]["next"]
            .as_str()
            .expect("next")
            .to_string();

        let bad = |r: &kervan::testing::TestResponse, code: &str| {
            assert_eq!((r.status, r.body["code"].as_str()), (400, Some(code)), "[{}] {}", t.name, r.text);
        };
        bad(&client.get("/api/items?after=garbage").await, "page.cursor");
        bad(&client.get(&format!("/api/items?after={next}x")).await, "page.cursor");
        bad(
            &client
                .get(&format!("/api/items?before={}", &next[1..]))
                .await,
            "page.cursor",
        );
        // Another order: the cursor belongs to `-score, id`.
        bad(
            &client
                .get(&format!("/api/items?sort=title&after={next}"))
                .await,
            "page.cursor",
        );
        // Another secret signed it.
        let other = app(&t, "another-secret-of-at-least-32-bytes!!");
        let foreign = other.get("/api/items").await;
        let foreign = foreign.body["pagination"]["next"].as_str().expect("next");
        bad(&client.get(&format!("/api/items?after={foreign}")).await, "page.cursor");
        // Only one of after, before, last.
        bad(
            &client
                .get(&format!("/api/items?after={next}&before={next}"))
                .await,
            "page.cursor_conflict",
        );
        bad(
            &client
                .get(&format!("/api/items?after={next}&last=true"))
                .await,
            "page.cursor_conflict",
        );
        bad(&client.get("/api/items?page=2").await, "query.not_enabled");
        bad(&client.get("/api/items?per_page=500").await, "page.per_page");
        t
    })
    .await;
}

#[tokio::test]
async fn without_total_counts_nothing() {
    each_backend(ddl, |t| async move {
        let client = app(&t, SECRET);
        seed(&client).await;
        let r = client.get("/api/counted?per_page=5&page=2").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(
            r.body["pagination"],
            json!({ "perPage": 5, "currentPage": 2, "from": 5, "to": 10, "hasNext": true }),
            "[{}]",
            t.name
        );
        let r = client.get("/api/counted?per_page=5&page=3").await;
        assert_eq!((ids(&r.body).len(), &r.body["pagination"]["hasNext"]), (3, &json!(false)), "[{}]", t.name);
        let r = client.get("/api/counted?per_page=13").await;
        assert_eq!(r.body["pagination"]["hasNext"], json!(false), "[{}] exactly one page", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn openapi_describes_cursor_pages() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.prefix("/api").cursor_secret(SECRET);
    let items = api.resource("items", &items::TABLE);
    items.cursor_paginate(PER_PAGE).order([desc(items::SCORE)]);
    api.resource("counted", &items::TABLE)
        .paginate(PER_PAGE)
        .without_total();
    api.openapi("/openapi.json");
    let client = api.build().expect("build").test_client();
    let doc = client.get("/api/openapi.json").await.body;
    let params: Vec<&str> = doc["paths"]["/api/items"]["get"]["parameters"]
        .as_array()
        .expect("params")
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert_eq!(params, ["per_page", "after", "before", "last"]);
    let cursor = &doc["components"]["schemas"]["CursorPagination"];
    assert_eq!(cursor["required"], json!(["perPage", "next", "previous", "hasNext", "hasPrevious"]));
    let counted = &doc["components"]["schemas"]["PaginationWithoutTotal"];
    assert_eq!(counted["required"], json!(["perPage", "currentPage", "from", "to", "hasNext"]));
}

#[tokio::test]
async fn build_checks_order_secret_and_column_types() {
    let build = |secret: Option<&str>, order: bool, json: bool| {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        if let Some(secret) = secret {
            api.cursor_secret(secret);
        }
        let items = api.resource("items", &items::TABLE);
        let endpoint = items.cursor_paginate(PER_PAGE);
        if order {
            endpoint.order([asc(items::TITLE)]);
        }
        if json {
            endpoint.sortable([items::DATA]);
        }
        api.build().err().map(|e| e.codes()).unwrap_or_default()
    };
    assert!(build(Some(SECRET), true, false).is_empty());
    assert_eq!(build(Some(SECRET), false, false), ["KERVAN-E080"]);
    assert_eq!(build(None, true, false), ["KERVAN-E081"]);
    assert_eq!(build(Some("short"), true, false), ["KERVAN-E081"]);
    assert_eq!(build(Some(SECRET), true, true), ["KERVAN-E082"]);
}
