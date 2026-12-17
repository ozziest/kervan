//! The examples of the view reference (the website's "Views" page and llm/resources.md), run on every
//! backend. Each case is one line of the reference: a request, and the answer it gets. When
//! views change, this test fails until the reference is updated.

use crate::common::schema::relations::POST_AUTHOR;
use crate::common::schema::{ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::ShowResult;
use kervan::context::EndpointKind;
use kervan::prelude::*;
use kervan::record::Record;
use kervan::schema::ColumnType;
use kervan::testing::TestClient;
use serde_json::{Value, json};

/// The view's map: the first letter of the name, and the order the maps ran in.
fn add_initial(mut row: Record, _req: &Request) -> Result<Record, Halt> {
    let initial: String = row.require_str(users::NAME)?.chars().take(1).collect();
    row.set_extra("initial", initial);
    row.set_extra("maps", json!(["view"]));
    Ok(row)
}

/// A map that tries to bring the hidden email back, as a column and as an extra.
fn leak_email(mut row: Record, _req: &Request) -> Result<Record, Halt> {
    row.set(users::EMAIL, "leaked@x.io");
    row.set_extra("email", "leaked@x.io");
    Ok(row)
}

fn public_user() -> View {
    View::new(&users::TABLE)
        .hide([users::EMAIL, users::CREATED_AT, users::UPDATED_AT])
        .map(add_initial)
        .map(leak_email)
        .document_field("initial", ColumnType::Text)
}

/// The app's map, on every endpoint: it runs after the view's maps.
fn app_map(mut row: Record, req: &Request) -> Result<Record, Halt> {
    if let Some(Value::Array(mut maps)) = row.get_named("maps").cloned() {
        maps.push(json!("app"));
        row.set_extra("maps", maps);
    }
    if let Some(user) = req.header("x-user") {
        row.set_extra("seen_by", user.to_string());
    }
    Ok(row)
}

/// The app's map on paginate endpoints only.
fn mark_listed(mut row: Record, _req: &Request) -> Result<Record, Halt> {
    row.set_extra("listed", true);
    Ok(row)
}

/// A map that refuses a row: its error is the response.
fn refuse_banned(row: Record, _req: &Request) -> Result<Record, Halt> {
    if row.require_str(users::NAME)? == "Banned" {
        return Err(ApiError::forbidden("user.banned", "This user is banned.").into());
    }
    Ok(row)
}

/// An `after_query` hook still sees the hidden email: the view runs after it.
async fn email_domain(mut ctx: ShowResult<()>) -> HookResult<ShowResult<()>> {
    let domain = ctx
        .item
        .require_str(users::EMAIL)?
        .split('@')
        .nth(1)
        .unwrap_or("")
        .to_string();
    ctx.item.set_extra("email_domain", domain);
    Ok(ctx)
}

fn build(t: &TestDb) -> kervan::BuiltApp<()> {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    api.map_records(app_map);
    api.map_records_for([EndpointKind::Paginate], mark_listed);

    let users_resource = api.resource("users", &users::TABLE);
    users_resource.view(public_user());
    users_resource.show().after_query(email_domain);
    users_resource
        .paginate(PerPage { default: 10, min: 1, max: 10 })
        .default_sort([asc(users::ID)])
        .fields([users::ID, users::NAME, users::EMAIL]);
    users_resource
        .insert()
        .fillable([users::EMAIL, users::NAME])
        .view(View::new(&users::TABLE).map(refuse_banned));
    users_resource
        .update()
        .fillable([users::NAME])
        .transaction()
        .view(View::new(&users::TABLE).map(refuse_banned));

    let raw = api.resource("raw_users", &users::TABLE);
    raw.view(public_user());
    raw.show().view(View::raw(&users::TABLE));

    let posts_resource = api.resource("posts", &posts::TABLE);
    posts_resource.show().include(POST_AUTHOR, public_user());
    posts_resource
        .paginate(PerPage { default: 10, min: 1, max: 10 })
        .default_sort([asc(posts::ID)])
        .include(POST_AUTHOR, public_user());
    api.build().expect("build")
}

async fn seed(t: &TestDb) {
    t.exec(
        "INSERT INTO users (email, name, age) VALUES ('ada@x.io', 'Ada', 36), ('grace@y.io', 'Grace', NULL);
         INSERT INTO posts (title, user_id) VALUES ('Rust', 1)",
    )
    .await;
}

/// One line of the reference: the request, which part of the answer to show (`""`: all of
/// it, `"first"`: the first row of a page, a key: that value), and the answer.
const CASES: &[(&str, &str, &str)] = &[
    ("/api/users/1", "", r#"{"id":1,"name":"Ada","age":36,"email_domain":"x.io","initial":"A","maps":["view","app"]}"#),
    (
        "/api/raw_users/1",
        "",
        r#"{"id":1,"email":"ada@x.io","name":"Ada","age":36,"created_at":null,"updated_at":null}"#,
    ),
    ("/api/users?fields=id", "first", r#"{"id":1,"initial":"A","maps":["view","app"],"listed":true}"#),
    (
        "/api/users?fields=id,initial",
        "error",
        r#"400 {"code":"fields.unknown","message":"`fields` names a column the table does not have.","params":{}}"#,
    ),
    ("/api/users?fields=name,email", "first", r#"{"name":"Ada","initial":"A","maps":["view","app"],"listed":true}"#),
    ("/api/posts/1?with=author", "author", r#"{"id":1,"name":"Ada","age":36,"initial":"A","maps":["view","app"]}"#),
    (
        "/api/posts?with=author",
        "first",
        r#"{"id":1,"title":"Rust","user_id":1,"deleted_at":null,"author":{"id":1,"name":"Ada","age":36,"initial":"A","maps":["view","app"],"listed":true},"listed":true}"#,
    ),
];

async fn answer(client: &TestClient, path: &str, part: &str) -> String {
    let r = client.get(path).await;
    if part == "error" {
        return format!("{} {}", r.status, r.body);
    }
    assert_eq!(r.status, 200, "{path}: {}", r.text);
    let shown = match part {
        "" => r.body.clone(),
        "first" => r.body["data"][0].clone(),
        key => r.body[key].clone(),
    };
    shown.to_string()
}

#[tokio::test]
async fn every_view_example_of_the_reference() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let app = build(&t);
        let client = app.test_client();
        let mut wrong = Vec::new();
        let mut check = |what: String, want: &str, got: String| {
            if got != want {
                wrong.push(format!("{what}\n    want: {want}\n    got:  {got}"));
            }
        };
        for (path, part, want) in CASES {
            check(format!("{path} [{part}]"), want, answer(&client, path, part).await);
        }
        let seen = answer(&client.with_header("x-user", "7"), "/api/users/2", "").await;
        check("/api/users/2 (x-user: 7)".into(), r#"{"id":2,"name":"Grace","age":null,"email_domain":"y.io","initial":"G","maps":["view","app"],"seen_by":"7"}"#, seen);

        // A map's error is the response. Without a transaction the row is already written.
        let r = client.post("/api/users", json!({ "email": "b@x.io", "name": "Banned" })).await;
        check("POST /api/users Banned".into(), r#"403 {"code":"user.banned","message":"This user is banned.","params":{}}"#, format!("{} {}", r.status, r.body));
        check("users after the insert".into(), "3", t.count("users").await.to_string());
        // With `.transaction()` the write is rolled back.
        let r = client.put("/api/users/1", json!({ "name": "Banned" })).await;
        check("PUT /api/users/1 Banned".into(), r#"403 {"code":"user.banned","message":"This user is banned.","params":{}}"#, format!("{} {}", r.status, r.body));
        let name = answer(&client, "/api/users/1", "name").await;
        check("name after the update".into(), r#""Ada""#, name);

        // The OpenAPI document: hidden columns are out, documented fields are in.
        let doc = app.openapi();
        let schemas = doc["components"]["schemas"].as_object().cloned().unwrap_or_default();
        let name = schemas.keys().find(|k| k.starts_with("users.without_")).cloned().unwrap_or_default();
        let properties: Vec<String> = schemas
            .get(&name)
            .and_then(|s| s["properties"].as_object())
            .map(|p| p.keys().cloned().collect())
            .unwrap_or_default();
        check("openapi".into(), "users.without_email_created_at_updated_at.add_initial.leak_email.app_map.partial: id, name, age, initial", format!("{name}: {}", properties.join(", ")));

        assert!(wrong.is_empty(), "[{}] the reference is out of date:\n{}", t.name, wrong.join("\n"));
        t
    })
    .await;
}

/// The build checks of views, one per line of the reference.
#[tokio::test]
async fn views_that_cannot_work_stop_the_build() {
    let cases: Vec<(View, &str)> = vec![
        (View::new(&posts::TABLE), "KERVAN-E021"),
        (View::new(&users::TABLE).hide([posts::TITLE]), "KERVAN-E010"),
        (View::new(&users::TABLE).document_field("name", ColumnType::Text), "KERVAN-E034"),
        (
            View::new(&users::TABLE)
                .document_field("initial", ColumnType::Text)
                .document_field("initial", ColumnType::Text),
            "KERVAN-E034",
        ),
    ];
    for (view, code) in cases {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.resource("users", &users::TABLE).view(view).show();
        let errors = api.build().err().expect("build must fail");
        assert_eq!(errors.codes(), [code], "{errors}");
    }
}
