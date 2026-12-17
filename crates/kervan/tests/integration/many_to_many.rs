//! Many-to-many over a pivot table: students, courses and the enrollments that link them.
//! `Relation::through` in includes (with pivot columns). On every backend.

use crate::common::{TestDb, each_backend};
use kervan::BeforeLink;
use kervan::prelude::*;
use kervan::schema::Relation;
use kervan::testing::TestClient;
use serde_json::{Value, json};

pub mod students {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("students", ID, &[ID, NAME]);
    pub const ID: Column = Column::new("students", "id", ColumnType::BigInt);
    pub const NAME: Column = Column::new("students", "name", ColumnType::Text);
}

pub mod courses {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("courses", ID, &[ID, TITLE, CREDITS, DELETED_AT]);
    pub const ID: Column = Column::new("courses", "id", ColumnType::BigInt);
    pub const TITLE: Column = Column::new("courses", "title", ColumnType::Text);
    pub const CREDITS: Column = Column::new("courses", "credits", ColumnType::Integer);
    pub const DELETED_AT: Column = Column::new("courses", "deleted_at", ColumnType::Timestamp).nullable();
}

pub mod enrollments {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("enrollments", ID, &[ID, STUDENT_ID, COURSE_ID, GRADE]);
    pub const ID: Column = Column::new("enrollments", "id", ColumnType::BigInt);
    pub const STUDENT_ID: Column = Column::new("enrollments", "student_id", ColumnType::BigInt);
    pub const COURSE_ID: Column = Column::new("enrollments", "course_id", ColumnType::BigInt);
    pub const GRADE: Column = Column::new("enrollments", "grade", ColumnType::Integer).nullable();
}

pub const STUDENT_COURSES: Relation =
    Relation::through("courses", students::ID, enrollments::STUDENT_ID, enrollments::COURSE_ID, courses::ID);
pub const COURSE_STUDENTS: Relation =
    Relation::through("students", courses::ID, enrollments::COURSE_ID, enrollments::STUDENT_ID, students::ID);
pub const COURSE_ENROLLMENTS: Relation = Relation::has_many("enrollments", courses::ID, enrollments::COURSE_ID);

pub fn ddl(backend: &str) -> String {
    let (id, ts) = match backend {
        "postgres" => ("BIGSERIAL PRIMARY KEY", "TIMESTAMPTZ"),
        "mysql" => ("BIGINT AUTO_INCREMENT PRIMARY KEY", "DATETIME(6)"),
        _ => ("INTEGER PRIMARY KEY AUTOINCREMENT", "TIMESTAMP"),
    };
    let big = if backend == "sqlite" { "INTEGER" } else { "BIGINT" };
    format!(
        "CREATE TABLE students (id {id}, name TEXT NOT NULL);
         CREATE TABLE courses (id {id}, title TEXT NOT NULL, credits INTEGER NOT NULL, deleted_at {ts});
         CREATE TABLE enrollments (
             id {id},
             student_id {big} NOT NULL REFERENCES students (id),
             course_id {big} NOT NULL REFERENCES courses (id),
             grade INTEGER,
             UNIQUE (student_id, course_id)
         )"
    )
}

/// Ayse (1): Math (10, grade 85), Physics (11, grade 70) and the deleted Biology (13).
/// Mehmet (2): Math (no grade). Can (3): nothing. Nobody takes Chemistry (12).
pub async fn seed(t: &TestDb) {
    t.exec(
        "INSERT INTO students (id, name) VALUES (1, 'Ayse'), (2, 'Mehmet'), (3, 'Can');
         INSERT INTO courses (id, title, credits, deleted_at) VALUES
             (10, 'Math', 5, NULL), (11, 'Physics', 3, NULL), (12, 'Chemistry', 4, NULL),
             (13, 'Biology', 6, '2026-01-01 00:00:00');
         INSERT INTO enrollments (student_id, course_id, grade) VALUES
             (1, 10, 85), (1, 11, 70), (2, 10, NULL), (1, 13, 90)",
    )
    .await;
}

fn titles(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["title"].as_str().map(str::to_string))
        .collect()
}

fn include_app(t: &TestDb, courses: Include) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let students = api.resource("students", &students::TABLE);
    students
        .paginate(PerPage { default: 10, min: 10, max: 10 })
        .include_spec(courses.clone());
    students.show().include_spec(courses);
    api.resource("courses", &courses::TABLE)
        .soft_delete(courses::DELETED_AT);
    api.build().expect("build").test_client()
}

#[tokio::test]
async fn a_through_include_brings_the_other_rows_not_the_pivot() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = include_app(
            &t,
            Include::new(STUDENT_COURSES, View::raw(&courses::TABLE))
                .order_by([asc(courses::TITLE)])
                .unlimited("a student takes a few courses"),
        );

        let r = client.get("/api/students?with=courses").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let data = &r.body["data"];
        assert_eq!(titles(&data[0]["courses"]), ["Math", "Physics"], "[{}] the deleted course is left out", t.name);
        assert_eq!(titles(&data[1]["courses"]), ["Math"], "[{}]", t.name);
        assert_eq!(data[2]["courses"], json!([]), "[{}] no enrollment: an empty list", t.name);
        assert_eq!(
            data[0]["courses"][0],
            json!({ "id": 10, "title": "Math", "credits": 5, "deleted_at": null }),
            "[{}] only the course's own columns",
            t.name
        );

        let r = client.get("/api/students/2?with=courses").await;
        assert_eq!(titles(&r.body["courses"]), ["Math"], "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn pivot_columns_come_under_pivot() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = include_app(
            &t,
            Include::new(STUDENT_COURSES, View::new(&courses::TABLE).hide([courses::DELETED_AT]))
                .pivot([enrollments::GRADE])
                .fields([courses::TITLE])
                .unlimited("a student takes a few courses"),
        );

        let r = client.get("/api/students/1?with=courses").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(
            r.body["courses"],
            json!([
                { "id": 10, "title": "Math", "credits": 5, "pivot": { "grade": 85 } },
                { "id": 11, "title": "Physics", "credits": 3, "pivot": { "grade": 70 } }
            ]),
            "[{}]",
            t.name
        );
        let r = client.get("/api/students/2?with=courses{title}").await;
        assert_eq!(
            r.body["courses"],
            json!([{ "title": "Math", "pivot": { "grade": null } }]),
            "[{}] {}",
            t.name,
            r.text
        );
        t
    })
    .await;
}

#[tokio::test]
async fn a_through_limit_counts_each_parent_on_its_own() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = include_app(
            &t,
            Include::new(STUDENT_COURSES, View::raw(&courses::TABLE))
                .order_by([desc(courses::CREDITS)])
                .pivot([enrollments::GRADE])
                .limit(1),
        );
        let r = client.get("/api/students?with=courses").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let data = &r.body["data"];
        assert_eq!(titles(&data[0]["courses"]), ["Math"], "[{}] the most credits first", t.name);
        assert_eq!(data[0]["courses"][0]["pivot"], json!({ "grade": 85 }), "[{}]", t.name);
        assert_eq!(titles(&data[1]["courses"]), ["Math"], "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn pivot_needs_a_through_relation_and_its_own_columns() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.resource("courses", &courses::TABLE)
        .show()
        .include_spec(
            Include::new(COURSE_ENROLLMENTS, View::raw(&enrollments::TABLE))
                .pivot([enrollments::GRADE])
                .limit(5),
        )
        .include_spec(
            Include::new(COURSE_STUDENTS, View::raw(&students::TABLE))
                .pivot([students::NAME])
                .limit(5),
        );
    let errors = api.build().err().expect("build errors").to_string();
    assert_eq!(errors.matches("KERVAN-E090").count(), 2, "{errors}");
    assert!(errors.contains("not a through relation"), "{errors}");
    assert!(errors.contains("students.name, which is not a column of enrollments"), "{errors}");
}

fn filter_app(t: &TestDb) -> (kervan::BuiltApp<()>, TestClient) {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    api.resource("students", &students::TABLE)
        .paginate(PerPage { default: 10, min: 10, max: 10 })
        .filter(students::NAME, [Op::Eq])
        .filter_related(STUDENT_COURSES, courses::TITLE, [Op::Eq, Op::In])
        .filter_related(STUDENT_COURSES, courses::CREDITS, [Op::Gt, Op::Lt]);
    let courses = api.resource("courses", &courses::TABLE);
    courses.soft_delete(courses::DELETED_AT);
    courses
        .list_all()
        .filter_related(COURSE_ENROLLMENTS, enrollments::GRADE, [Op::Gte, Op::Null]);
    let app = api.build().expect("build");
    let client = app.test_client();
    (app, client)
}

fn names(value: &Value) -> Vec<String> {
    value["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn a_through_filter_finds_each_row_once() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (_, client) = filter_app(&t);
        let q = |raw: &str| format!("/api/students?q={}", crate::query::urlencode(raw));

        let r = client.get(&q(r#"{"courses.title":"Math"}"#)).await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(names(&r.body), ["Ayse", "Mehmet"], "[{}]", t.name);
        assert_eq!(r.body["pagination"]["total"], 2, "[{}]", t.name);

        let r = client
            .get(&q(r#"{"courses.title.$in":["Math","Physics"]}"#))
            .await;
        assert_eq!(names(&r.body), ["Ayse", "Mehmet"], "[{}] Ayse takes both, comes once", t.name);
        assert_eq!(r.body["pagination"]["total"], 2, "[{}] COUNT(*) is not doubled", t.name);

        let r = client.get(&q(r#"{"courses.title":"Biology"}"#)).await;
        assert_eq!(names(&r.body), Vec::<String>::new(), "[{}] a deleted course never matches", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn conditions_of_one_group_describe_the_same_row() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (_, client) = filter_app(&t);
        let q = |raw: &str| format!("/api/students?q={}", crate::query::urlencode(raw));

        // Physics has 3 credits: no single course is both Physics and over 4 credits.
        let r = client
            .get(&q(r#"{"courses.title":"Physics","courses.credits.$gt":4}"#))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(names(&r.body), Vec::<String>::new(), "[{}] same course", t.name);

        // `$or.`: Physics, or any course over 4 credits (Math).
        let r = client
            .get(&q(r#"{"courses.title":"Physics","$or.courses.credits.$gt":4}"#))
            .await;
        assert_eq!(names(&r.body), ["Ayse", "Mehmet"], "[{}] either", t.name);

        // Separate groups: takes Physics, and (maybe another) course over 4 credits.
        let r = client
            .get(&q(r#"[{"courses.title":"Physics"},{"courses.credits.$gt":4}]"#))
            .await;
        assert_eq!(names(&r.body), ["Ayse"], "[{}] each on its own", t.name);

        // Mixed with a column of the table itself.
        let r = client
            .get(&q(r#"{"name":"Mehmet","courses.credits.$lt":4}"#))
            .await;
        assert_eq!(names(&r.body), Vec::<String>::new(), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_has_many_filter_uses_exists_too() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (_, client) = filter_app(&t);
        let q = |raw: &str| format!("/api/courses/all?q={}", crate::query::urlencode(raw));

        let r = client.get(&q(r#"{"enrollments.grade.$gte":80}"#)).await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(titles(&r.body), ["Math"], "[{}] Biology (90) is deleted itself", t.name);

        let r = client.get(&q(r#"{"enrollments.grade":null}"#)).await;
        assert_eq!(titles(&r.body), ["Math"], "[{}] Mehmet has no grade yet", t.name);
        t
    })
    .await;
}

/// Every course but Physics (11).
async fn no_physics(_ctx: kervan::scope::ScopeCtx<()>) -> kervan::scope::ScopeResult {
    Ok(kervan::scope::Scope::where_in(courses::ID, [10, 12, 13]))
}

#[tokio::test]
async fn the_related_table_s_row_scope_holds_inside_exists() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.scope(&courses::TABLE, no_physics);
        api.resource("students", &students::TABLE)
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .filter_related(STUDENT_COURSES, courses::TITLE, [Op::Eq]);
        let client = api.build().expect("build").test_client();
        let r = client
            .get(&format!("/api/students?q={}", crate::query::urlencode(r#"{"courses.title":"Physics"}"#)))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(names(&r.body), Vec::<String>::new(), "[{}] a course outside the scope never matches", t.name);
        t
    })
    .await;
}

// ----- /students/{student_id}/courses: reading and writing links -----

fn student_parent() -> kervan::parents::Parent {
    kervan::parents::Parent::new("students", students::ID)
        .param("student_id")
        .link(enrollments::STUDENT_ID)
}

/// At most 3 courses per student.
async fn at_most_three(ctx: BeforeLink<()>) -> HookResult<BeforeLink<()>> {
    if ctx.linked.len() + ctx.attach.len() - ctx.detach.len() > 3 {
        return Err(ApiError::bad_request("courses.too_many", "At most 3 courses.").into());
    }
    Ok(ctx)
}

/// New enrollments start with grade 0.
async fn grade_zero(mut ctx: BeforeLink<()>) -> HookResult<BeforeLink<()>> {
    ctx.set(enrollments::GRADE, 0);
    Ok(ctx)
}

fn links_app(t: &TestDb) -> (kervan::BuiltApp<()>, TestClient) {
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let mut api = Api::new(config, t.db.clone(), ());
    api.prefix("/api");
    let courses = api.resource("courses", &courses::TABLE);
    courses.soft_delete(courses::DELETED_AT);
    courses.under(student_parent()).through(STUDENT_COURSES);
    courses
        .paginate(PerPage { default: 10, min: 10, max: 10 })
        .sortable([courses::TITLE]);
    courses.show();
    courses
        .attach()
        .max_ids(3)
        .before_link(at_most_three)
        .before_link(grade_zero);
    courses.detach();
    courses.sync().before_link(at_most_three);
    let app = api.build().expect("build");
    let client = app.test_client();
    (app, client)
}

async fn grades(t: &TestDb) -> Vec<(i64, i64, Option<i64>)> {
    let rows = kervan::Db::new(t.db.clone())
        .raw("SELECT student_id, course_id, grade FROM enrollments ORDER BY student_id, course_id", [])
        .await
        .expect("enrollments");
    rows.iter()
        .map(|r| {
            (
                r.as_map()["student_id"].as_i64().unwrap_or(0),
                r.as_map()["course_id"].as_i64().unwrap_or(0),
                r.as_map()["grade"].as_i64(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_through_resource_lists_the_linked_rows() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (_, client) = links_app(&t);

        let r = client.get("/api/students/1/courses?sort=title").await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(titles(&r.body["data"]), ["Math", "Physics"], "[{}] Biology is deleted", t.name);
        assert_eq!(r.body["pagination"]["total"], 2, "[{}]", t.name);

        assert_eq!(client.get("/api/students/3/courses").await.body["data"], json!([]), "[{}]", t.name);
        assert_eq!(client.get("/api/students/9/courses").await.status, 404, "[{}] no student", t.name);

        assert_eq!(client.get("/api/students/2/courses/10").await.body["title"], "Math", "[{}]", t.name);
        assert_eq!(client.get("/api/students/2/courses/11").await.status, 404, "[{}] not linked", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn attach_links_new_rows_and_skips_linked_ones() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (_, client) = links_app(&t);

        let r = client
            .post("/api/students/2/courses", json!({ "ids": [12, 10] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body, json!({ "attached": [12] }), "[{}] Math was linked already", t.name);
        assert_eq!(
            grades(&t).await,
            [(1, 10, Some(85)), (1, 11, Some(70)), (1, 13, Some(90)), (2, 10, None), (2, 12, Some(0))],
            "[{}] the hook set the new link's grade",
            t.name
        );

        let r = client
            .post("/api/students/2/courses", json!({ "ids": [10] }))
            .await;
        assert_eq!(r.body, json!({ "attached": [] }), "[{}] again: nothing to do", t.name);

        let r = client
            .post("/api/students/3/courses", json!({ "ids": [99] }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(crate::common::codes(&r.body), json!({ "ids": ["reference"] }), "[{}]", t.name);

        let r = client
            .post("/api/students/3/courses", json!({ "ids": [13] }))
            .await;
        assert_eq!(crate::common::codes(&r.body), json!({ "ids": ["reference"] }), "[{}] deleted", t.name);

        for body in [json!({ "ids": "10" }), json!({ "ids": ["x"] }), json!({}), json!({ "ids": [10], "x": 1 })] {
            let r = client.post("/api/students/3/courses", body.clone()).await;
            assert_eq!(r.body["code"], "link.ids", "[{}] {body}", t.name);
        }
        let r = client
            .post("/api/students/3/courses", json!({ "ids": [10, 11, 12, 13] }))
            .await;
        assert_eq!(r.body["code"], "link.too_many", "[{}]", t.name);
        assert_eq!(
            client
                .post("/api/students/9/courses", json!({ "ids": [10] }))
                .await
                .status,
            404
        );
        t
    })
    .await;
}

#[tokio::test]
async fn detach_removes_the_link_not_the_row() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (_, client) = links_app(&t);

        let r = client.delete("/api/students/1/courses/11").await;
        assert_eq!(r.status, 204, "[{}] {}", t.name, r.text);
        assert_eq!(grades(&t).await, [(1, 10, Some(85)), (1, 13, Some(90)), (2, 10, None)], "[{}]", t.name);
        assert_eq!(client.delete("/api/students/1/courses/11").await.status, 404, "[{}] gone", t.name);
        assert_eq!(client.delete("/api/students/3/courses/10").await.status, 404, "[{}] never linked", t.name);
        assert_eq!(client.delete("/api/students/1/courses/13").await.status, 404, "[{}] deleted course", t.name);
        let count = kervan::Db::new(t.db.clone())
            .raw("SELECT id FROM courses", [])
            .await
            .expect("courses")
            .len();
        assert_eq!(count, 4, "[{}] the course itself stays", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn sync_makes_the_links_exactly_the_list() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (_, client) = links_app(&t);

        let r = client
            .put("/api/students/1/courses", json!({ "ids": [10, 12] }))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        assert_eq!(r.body, json!({ "attached": [12], "detached": [11] }), "[{}]", t.name);
        assert_eq!(
            grades(&t).await,
            [(1, 10, Some(85)), (1, 12, None), (1, 13, Some(90)), (2, 10, None)],
            "[{}] Math keeps its grade; the link to the deleted Biology is not touched",
            t.name
        );

        let r = client
            .put("/api/students/1/courses", json!({ "ids": [] }))
            .await;
        assert_eq!(r.body, json!({ "attached": [], "detached": [10, 12] }), "[{}]", t.name);

        let r = client
            .put("/api/students/2/courses", json!({ "ids": [99, 10] }))
            .await;
        assert_eq!(crate::common::codes(&r.body), json!({ "ids": ["reference"] }), "[{}]", t.name);
        assert!(grades(&t).await.contains(&(2, 10, None)), "[{}] rolled back as a whole", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn a_before_link_hook_can_refuse() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        kervan::Db::new(t.db.clone())
            .raw_execute("INSERT INTO courses (id, title, credits) VALUES (14, 'Art', 2)", [])
            .await
            .expect("art");
        let (_, client) = links_app(&t);
        // Ayse sees Math and Physics: 2 + 1 = 3 is fine, 2 + 2 = 4 is not.
        let r = client
            .post("/api/students/1/courses", json!({ "ids": [12, 14] }))
            .await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(r.body["code"], "courses.too_many", "[{}]", t.name);
        assert_eq!(grades(&t).await.len(), 4, "[{}] nothing written", t.name);
        let r = client
            .put("/api/students/1/courses", json!({ "ids": [10, 12, 14] }))
            .await;
        assert_eq!(r.status, 200, "[{}] sync: 3 after the change: {}", t.name, r.text);
        assert_eq!(r.body, json!({ "attached": [12, 14], "detached": [11] }), "[{}]", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn link_steps_match_explain() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (app, client) = links_app(&t);
        let route = |method: &str, path: &str| {
            app.routes()
                .into_iter()
                .find(|r| r.method == method && r.path == path)
                .expect("route")
        };
        let attach = route("POST", "/api/students/{student_id}/courses");
        let r = client
            .post("/api/students/2/courses", json!({ "ids": [11] }))
            .await;
        assert_eq!(r.steps(), attach.step_labels(), "[{}]", t.name);
        assert_eq!(attach.kind, "attach");
        let detach = route("DELETE", "/api/students/{student_id}/courses/{id}");
        let r = client.delete("/api/students/2/courses/11").await;
        assert_eq!(r.steps(), detach.step_labels(), "[{}]", t.name);
        let sync = route("PUT", "/api/students/{student_id}/courses");
        let r = client
            .put("/api/students/2/courses", json!({ "ids": [12] }))
            .await;
        assert_eq!(r.steps(), sync.step_labels(), "[{}]", t.name);
        let list = route("GET", "/api/students/{student_id}/courses");
        assert!(
            list.explain()
                .contains("JOIN enrollments WHERE enrollments.student_id = {student_id}"),
            "{}",
            list.explain()
        );
        t
    })
    .await;
}

#[tokio::test]
async fn a_through_resource_is_checked_at_startup() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let plain = api.resource("courses", &courses::TABLE);
    plain.attach(); // no .through
    let wrong = api.resource("wrong", &courses::TABLE);
    wrong.through(STUDENT_COURSES); // no parent
    wrong.insert(); // a through resource writes no rows
    wrong.sync().max_ids(0);
    let other = api.resource("other", &students::TABLE);
    other
        .under(
            kervan::parents::Parent::new("courses", courses::ID)
                .param("course_id")
                .link(enrollments::COURSE_ID),
        )
        .through(STUDENT_COURSES); // ends at courses, not students
    let errors = api.build().err().expect("build errors");
    let text = errors.to_string();
    assert_eq!(
        errors
            .codes()
            .iter()
            .filter(|c| **c == "KERVAN-E091")
            .count(),
        6,
        "{text}"
    );
    assert!(text.contains("has no .through(..)"), "{text}");
    assert!(text.contains("has no .under(..)"), "{text}");
    assert!(text.contains("does not change courses rows"), "{text}");
    assert!(text.contains("max_ids(0)"), "{text}");
    assert!(text.contains("does not end at students"), "{text}");
    assert!(text.contains("the last parent must be students.id"), "{text}");
}

#[tokio::test]
async fn the_document_describes_links_and_pivot_columns() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let (app, client) = links_app(&t);
        let doc = app.openapi().clone();
        assert_eq!(crate::openapi_check::openapi_errors(&doc), Vec::<String>::new(), "[{}]", t.name);
        let cases = [
            ("POST", json!({ "ids": [12] }), true),
            ("POST", json!({ "ids": [1, 2, 3, 4] }), false),
            ("POST", json!({ "ids": ["x"] }), false),
            ("PUT", json!({ "ids": [10] }), true),
            ("PUT", json!({ "list": [] }), false),
        ];
        for (method, body, fits) in cases {
            let template = "/api/students/{student_id}/courses";
            let misfits =
                crate::openapi_check::misfits(&doc, crate::openapi_check::body_schema(&doc, method, template), &body);
            assert_eq!(misfits.is_empty(), fits, "[{}] {method} {body}: {misfits:?}", t.name);
            let r = if method == "POST" {
                client.post("/api/students/2/courses", body.clone()).await
            } else {
                client.put("/api/students/2/courses", body.clone()).await
            };
            assert_eq!(r.status < 400, fits, "[{}] {method} {body}: {}", t.name, r.text);
            if let Some(schema) = crate::openapi_check::response_schema(&doc, method, template, r.status) {
                let wrong = crate::openapi_check::misfits(&doc, schema, &r.body);
                assert!(wrong.is_empty(), "[{}] {method} {body} → {}: {wrong:?}", t.name, r.text);
            }
        }
        t
    })
    .await;
}

#[tokio::test]
async fn an_include_with_pivot_columns_is_documented() {
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.prefix("/api");
    api.resource("students", &students::TABLE)
        .show()
        .include_spec(
            Include::new(STUDENT_COURSES, View::raw(&courses::TABLE))
                .pivot([enrollments::GRADE])
                .unlimited("a few"),
        );
    let app = api.build().expect("build");
    let doc = app.openapi();
    assert_eq!(crate::openapi_check::openapi_errors(doc), Vec::<String>::new());
    let shown = json!({
        "id": 1, "name": "Ayse",
        "courses": [{ "id": 10, "title": "Math", "credits": 5, "deleted_at": null, "pivot": { "grade": 85 } }]
    });
    let schema = crate::openapi_check::response_schema(doc, "GET", "/api/students/{id}", 200).expect("200");
    assert_eq!(crate::openapi_check::misfits(doc, schema, &shown), Vec::<String>::new());
    let missing = json!({ "id": 1, "name": "Ayse", "courses": [{ "id": 10, "title": "Math", "credits": 5, "deleted_at": null }] });
    assert!(!crate::openapi_check::misfits(doc, schema, &missing).is_empty(), "pivot is required");
}
