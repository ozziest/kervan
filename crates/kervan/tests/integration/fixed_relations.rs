//! Relations with fixed conditions: one shared table (`audiences(target_type, target_id, ..)`)
//! serves activities and news; `.where_eq(..)` / `.pivot_where_eq(..)` say which rows belong to
//! which relation. Reads add the condition, writes set it. On every backend.

use crate::common::{TestDb, codes, each_backend};
use kervan::parents::Parent;
use kervan::prelude::*;
use kervan::schema::Relation;
use kervan::scope::{Scope, ScopeCtx, ScopeResult};
use kervan::testing::TestClient;
use serde_json::{Value, json};

pub mod activities {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("activities", ID, &[ID, TITLE, COVER_ID]);
    pub const ID: Column = Column::new("activities", "id", ColumnType::BigInt);
    pub const TITLE: Column = Column::new("activities", "title", ColumnType::Text);
    pub const COVER_ID: Column = Column::new("activities", "cover_id", ColumnType::BigInt).nullable();
}

pub mod departments {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("departments", ID, &[ID, NAME]);
    pub const ID: Column = Column::new("departments", "id", ColumnType::BigInt);
    pub const NAME: Column = Column::new("departments", "name", ColumnType::Text);
}

pub mod audiences {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("audiences", ID, &[ID, TARGET_TYPE, TARGET_ID, DEPARTMENT_ID]);
    pub const ID: Column = Column::new("audiences", "id", ColumnType::BigInt);
    pub const TARGET_TYPE: Column = Column::new("audiences", "target_type", ColumnType::Varchar(20));
    pub const TARGET_ID: Column = Column::new("audiences", "target_id", ColumnType::BigInt);
    pub const DEPARTMENT_ID: Column = Column::new("audiences", "department_id", ColumnType::BigInt);
}

pub mod images {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("images", ID, &[ID, KIND, URL]);
    pub const ID: Column = Column::new("images", "id", ColumnType::BigInt);
    pub const KIND: Column = Column::new("images", "kind", ColumnType::Text);
    pub const URL: Column = Column::new("images", "url", ColumnType::Text);
}

/// activities.id ← audiences.target_id, only `target_type = 'activities'`.
pub const AUDIENCES: Relation = Relation::has_many("audiences", activities::ID, audiences::TARGET_ID)
    .where_eq(audiences::TARGET_TYPE, "activities");
/// activities ↔ departments over the shared pivot.
pub const DEPARTMENTS: Relation =
    Relation::through("departments", activities::ID, audiences::TARGET_ID, audiences::DEPARTMENT_ID, departments::ID)
        .pivot_where_eq(audiences::TARGET_TYPE, "activities");
/// activities.cover_id → images.id, only `kind = 'cover'`.
pub const COVER: Relation =
    Relation::has_one("cover", activities::COVER_ID, images::ID).where_eq(images::KIND, "cover");

pub fn ddl(backend: &str) -> String {
    let id = match backend {
        "postgres" => "BIGSERIAL PRIMARY KEY",
        "mysql" => "BIGINT AUTO_INCREMENT PRIMARY KEY",
        _ => "INTEGER PRIMARY KEY AUTOINCREMENT",
    };
    let big = if backend == "sqlite" { "INTEGER" } else { "BIGINT" };
    format!(
        "CREATE TABLE images (id {id}, kind TEXT NOT NULL, url TEXT NOT NULL);
         CREATE TABLE activities (id {id}, title TEXT NOT NULL, cover_id {big} REFERENCES images (id));
         CREATE TABLE departments (id {id}, name TEXT NOT NULL);
         CREATE TABLE audiences (
             id {id},
             target_type VARCHAR(20) NOT NULL,
             target_id {big} NOT NULL,
             department_id {big} NOT NULL REFERENCES departments (id)
         )"
    )
}

/// Activity 1 (Picnic, cover 1) is for Sales (1); activity 2 (Talk, an image of kind `logo`) for
/// nobody. News 1, which has the same target_id as activity 1, is for Support (2) and HR (3).
/// No explicit ids, so PostgreSQL's sequences stay right.
pub async fn seed(t: &TestDb) {
    t.exec(
        "INSERT INTO images (kind, url) VALUES ('cover', 'picnic.jpg');
         INSERT INTO images (kind, url) VALUES ('logo', 'talk.png');
         INSERT INTO images (kind, url) VALUES ('cover', 'x.jpg');
         INSERT INTO activities (title, cover_id) VALUES ('Picnic', 1);
         INSERT INTO activities (title, cover_id) VALUES ('Talk', 2);
         INSERT INTO departments (name) VALUES ('Sales');
         INSERT INTO departments (name) VALUES ('Support');
         INSERT INTO departments (name) VALUES ('HR');
         INSERT INTO audiences (target_type, target_id, department_id) VALUES
             ('activities', 1, 1), ('news', 1, 2), ('news', 1, 3)",
    )
    .await;
}

async fn audience_rows(t: &TestDb) -> Vec<(String, i64, i64)> {
    let rows = kervan::Db::new(t.db.clone())
        .raw("SELECT target_type, target_id, department_id FROM audiences ORDER BY target_type, target_id, department_id", [])
        .await
        .expect("audiences");
    rows.iter()
        .map(|r| {
            let m = r.as_map();
            (
                m["target_type"].as_str().unwrap_or_default().to_string(),
                m["target_id"].as_i64().unwrap_or(0),
                m["department_id"].as_i64().unwrap_or(0),
            )
        })
        .collect()
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["name"].as_str().map(str::to_string))
        .collect()
}

fn reads_app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    api.resource("activities", &activities::TABLE)
        .list_all()
        .include_spec(
            Include::new(AUDIENCES, View::raw(&audiences::TABLE)).unlimited("an activity has a few audiences"),
        )
        .include_spec(
            Include::new(DEPARTMENTS, View::raw(&departments::TABLE))
                .order_by([asc(departments::NAME)])
                .unlimited("an activity has a few departments"),
        )
        .include_spec(Include::new(COVER, View::raw(&images::TABLE)))
        .filter_related(DEPARTMENTS, departments::NAME, [Op::Eq])
        .filter_related(AUDIENCES, audiences::DEPARTMENT_ID, [Op::Eq])
        .filter_related(COVER, images::URL, [Op::Eq, Op::Null]);
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn includes_bring_only_the_relation_s_rows() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = reads_app(&t);
        let r = client
            .get("/api/activities/all?with=audiences,departments,cover")
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let picnic = &r.body[0];
        assert_eq!(
            picnic["audiences"].as_array().map(Vec::len),
            Some(1),
            "[{}] news rows left out: {}",
            t.name,
            r.text
        );
        assert_eq!(picnic["audiences"][0]["target_type"], "activities");
        assert_eq!(names(&picnic["departments"]), ["Sales"], "[{}] not Support/HR of the news", t.name);
        assert_eq!(picnic["cover"]["url"], "picnic.jpg");
        let talk = &r.body[1];
        assert_eq!(talk["audiences"], json!([]));
        assert_eq!(talk["cover"], Value::Null, "[{}] its image is a logo, not a cover", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn related_filters_see_only_the_relation_s_rows() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = reads_app(&t);
        let q = |raw: &str| format!("/api/activities/all?q={}", crate::query::urlencode(raw));
        let titles = |v: &Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a["title"].as_str().map(str::to_string))
                .collect()
        };

        let r = client.get(&q(r#"{"departments.name":"Sales"}"#)).await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(titles(&r.body), ["Picnic"]);
        let r = client.get(&q(r#"{"departments.name":"Support"}"#)).await;
        assert_eq!(titles(&r.body), Vec::<String>::new(), "[{}] Support is the news' audience", t.name);
        let r = client.get(&q(r#"{"audiences.department_id":3}"#)).await;
        assert_eq!(titles(&r.body), Vec::<String>::new(), "[{}]", t.name);
        // has_one: the join's ON holds the condition, so Talk's logo is no cover.
        let r = client.get(&q(r#"{"cover.url":"talk.png"}"#)).await;
        assert_eq!(titles(&r.body), Vec::<String>::new(), "[{}] {}", t.name, r.text);
        let r = client.get(&q(r#"{"cover.url":null}"#)).await;
        assert_eq!(titles(&r.body), ["Talk"], "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

fn nested_route_app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let list = api.resource("audiences", &audiences::TABLE);
    list.under(Parent::from_relation(AUDIENCES, "activities").param("activity_id"));
    list.list_all();
    list.show();
    list.insert().fillable([audiences::DEPARTMENT_ID]);
    list.delete();
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn a_nested_route_reads_and_writes_only_its_type() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = nested_route_app(&t);

        let r = client.get("/api/activities/1/audiences/all").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body.as_array().map(Vec::len), Some(1), "[{}] {}", t.name, r.text);
        assert_eq!(client.get("/api/activities/1/audiences/2").await.status, 404, "[{}] a news row", t.name);
        assert_eq!(client.delete("/api/activities/1/audiences/2").await.status, 404, "[{}]", t.name);

        let r = client
            .post("/api/activities/2/audiences", json!({ "department_id": 2 }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["target_type"], "activities", "[{}] Kervan sets it", t.name);
        assert_eq!(r.body["target_id"], 2);

        // The client cannot choose it: it is not fillable (KERVAN-E019 keeps it so).
        let r = client
            .post("/api/activities/2/audiences", json!({ "department_id": 3, "target_type": "news" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["target_type"], "activities", "[{}] an unknown key is dropped", t.name);
        t
    })
    .await;
}

fn links_app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let deps = api.resource("departments", &departments::TABLE);
    deps.under(
        Parent::new("activities", activities::ID)
            .param("activity_id")
            .link(audiences::TARGET_ID),
    )
    .through(DEPARTMENTS);
    deps.list_all();
    deps.attach();
    deps.detach();
    deps.sync();
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn attach_detach_and_sync_keep_other_types_untouched() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = links_app(&t);

        let r = client.get("/api/activities/1/departments/all").await;
        assert_eq!(names(&r.body), ["Sales"], "[{}] {}", t.name, r.text);

        let r = client
            .post("/api/activities/1/departments", json!({ "ids": [2] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["attached"], json!([2]), "[{}] news' Support link is not this one", t.name);

        let r = client.delete("/api/activities/1/departments/3").await;
        assert_eq!(r.status, 404, "[{}] HR is linked to the news only", t.name);

        let r = client
            .put("/api/activities/1/departments", json!({ "ids": [3] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(
            audience_rows(&t).await,
            [("activities".to_string(), 1, 3), ("news".to_string(), 1, 2), ("news".to_string(), 1, 3),],
            "[{}] sync wrote the type and left the news rows",
            t.name
        );
        t
    })
    .await;
}

fn nested_writes_app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    api.resource("activities", &activities::TABLE)
        .insert()
        .fillable([activities::TITLE])
        .nested(
            Nested::has_many(AUDIENCES, View::raw(&audiences::TABLE))
                .create([audiences::DEPARTMENT_ID])
                .max_items(5),
        )
        .nested(
            Nested::has_one(COVER, View::raw(&images::TABLE))
                .create([images::URL])
                .or_link(),
        );
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn nested_writes_set_the_fixed_columns() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = nested_writes_app(&t);
        let r = client
            .post(
                "/api/activities",
                json!({ "title": "Run", "audiences": [{ "department_id": 3 }], "cover": { "url": "run.jpg" } }),
            )
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["audiences"][0]["target_type"], "activities");
        assert_eq!(r.body["cover"]["kind"], "cover", "[{}] {}", t.name, r.text);

        let r = client
            .post(
                "/api/activities",
                json!({ "title": "Run", "audiences": [{ "department_id": 3, "target_type": "news" }] }),
            )
            .await;
        assert_eq!(codes(&r.body)["audiences.0.target_type"], json!(["not_allowed"]), "[{}] {}", t.name, r.text);

        // Linking a row of another kind: as if it did not exist.
        let r = client
            .post("/api/activities", json!({ "title": "Run", "cover": { "id": 2 } }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(codes(&r.body)["cover.id"], json!(["reference"]));
        let r = client
            .post("/api/activities", json!({ "title": "Run", "cover": { "id": 3 } }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn nested_through_links_write_the_pivot_s_fixed_column() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.resource("activities", &activities::TABLE)
            .insert()
            .fillable([activities::TITLE])
            .nested(
                Nested::through(DEPARTMENTS, View::raw(&departments::TABLE))
                    .link()
                    .max_items(5),
            );
        let client = api.build().expect("build").test_client();
        let r = client
            .post("/api/activities", json!({ "title": "Run", "departments": [2] }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let id = r.body["id"].as_i64().unwrap_or(0);
        assert!(
            audience_rows(&t)
                .await
                .contains(&("activities".to_string(), id, 2)),
            "[{}]",
            t.name
        );
        t
    })
    .await;
}

async fn sales_only(_ctx: ScopeCtx<()>) -> ScopeResult {
    Ok(Scope::where_in_select(
        activities::ID,
        audiences::TARGET_ID,
        Scope::fixed(AUDIENCES).and_in(audiences::DEPARTMENT_ID, [1, 2]),
    ))
}

#[tokio::test]
async fn scope_fixed_narrows_a_where_in_select() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.scope(&activities::TABLE, sales_only);
        api.resource("activities", &activities::TABLE).list_all();
        let client = api.build().expect("build").test_client();
        let r = client.get("/api/activities/all").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        // Activity 1 for Sales. Support (2) is the news' audience with target_id 1 too; without
        // the fixed condition it would also let activity 1 through, never activity 2.
        assert_eq!(r.body.as_array().map(Vec::len), Some(1), "[{}] {}", t.name, r.text);
        assert_eq!(r.body[0]["title"], "Picnic");
        t
    })
    .await;
}

#[tokio::test]
async fn fixed_columns_cannot_be_written_by_the_client() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let list = api.resource("audiences", &audiences::TABLE);
    list.under(Parent::from_relation(AUDIENCES, "activities").param("activity_id"));
    list.insert()
        .fillable([audiences::DEPARTMENT_ID, audiences::TARGET_TYPE]);
    api.resource("activities", &activities::TABLE)
        .insert()
        .fillable([activities::TITLE])
        .nested(
            Nested::has_many(AUDIENCES, View::raw(&audiences::TABLE))
                .create([audiences::DEPARTMENT_ID, audiences::TARGET_TYPE])
                .max_items(5),
        );
    let text = api.build().err().expect("build errors").to_string();
    assert!(text.contains("KERVAN-E019") && text.contains("audiences.target_type is a fixed condition"), "{text}");
    assert!(text.contains("KERVAN-E124") && text.contains("a fixed column of the relation"), "{text}");
}

#[test]
fn describe_shows_the_fixed_conditions() {
    assert_eq!(AUDIENCES.describe(), "activities.id ← audiences.target_id WHERE audiences.target_type = 'activities'");
    assert_eq!(
        DEPARTMENTS.describe(),
        "activities.id ← audiences.target_id · audiences.department_id → departments.id WHERE audiences.target_type = 'activities'"
    );
}

#[tokio::test]
async fn a_has_one_parent_must_match_the_condition() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        // /covers/{cover_id}/activities: the parent is the image, which must be a cover.
        let list = api.resource("activities", &activities::TABLE);
        list.under(Parent::from_relation(COVER, "covers").param("cover_id"));
        list.list_all();
        let client = api.build().expect("build").test_client();
        let r = client.get("/api/covers/1/activities/all").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body[0]["title"], "Picnic");
        let r = client.get("/api/covers/2/activities/all").await;
        assert_eq!(r.status, 404, "[{}] image 2 is a logo: {}", t.name, r.text);
        t
    })
    .await;
}
