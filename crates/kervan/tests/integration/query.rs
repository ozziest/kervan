//! The query language: `fields`, `sort`, `q` (and related filters), `trashed`. On both backends.

use crate::common::schema::relations::{POST_AUTHOR, USER_POSTS};
use crate::common::schema::{ddl, notes, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

/// The filters of `GET /users`, as a preset: one line per column.
fn user_filters(endpoint: &mut kervan::Paginate<()>) {
    endpoint
        .filter(users::AGE, Ops::COMPARE)
        .filter(users::AGE, Ops::NULLS)
        .filter(users::AGE, Ops::RANGE)
        .filter(users::NAME, Ops::TEXT)
        .filter(users::ID, Ops::SET);
}

fn app(t: &TestDb) -> (kervan::BuiltApp<()>, TestClient) {
    let users_resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::EMAIL, users::NAME, users::AGE]);
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .fields([users::ID, users::NAME, users::AGE])
            .sortable([users::NAME, users::AGE])
            .default_sort([desc(users::AGE)])
            .with(user_filters);
        resource.list_all();
        resource
            .show()
            .fields_any()
            .filter(users::AGE, Ops::COMPARE);
    };
    let posts_resource = |api: &mut Api<_>| {
        let resource = api.resource("posts", &posts::TABLE);
        resource.insert().fillable([posts::TITLE, posts::USER_ID]);
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .filter_related(POST_AUTHOR, users::NAME, Ops::TEXT);
    };
    let notes_resource = |api: &mut Api<_>| {
        let resource = api.resource("notes", &notes::TABLE);
        resource.soft_delete(notes::DELETED_AT);
        resource.insert().fillable([notes::TITLE]);
        resource.delete();
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .with_trashed()
            .filter(notes::ID, Ops::EQUALITY);
        resource.list_all();
        resource.show().with_trashed();
    };
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    let app = {
        let mut api = Api::new(config, t.db.clone(), ());
        api.prefix("/api");
        (users_resource)(&mut api);
        (posts_resource)(&mut api);
        (notes_resource)(&mut api);
        api.build().expect("build")
    };
    let client = app.test_client();
    (app, client)
}

/// Ada 36, Bob (no age), Cem 30, Dan 30 → ids 1..=4.
async fn seed(client: &TestClient) {
    for (name, age) in [("Ada", Some(36)), ("Bob", None), ("Cem", Some(30)), ("Dan", Some(30))] {
        let email = format!("{}@x.io", name.to_lowercase());
        let r = client
            .post("/api/users", json!({ "email": email, "name": name, "age": age }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
}

async fn names(client: &TestClient, query: &str) -> Vec<String> {
    let r = client.get(&format!("/api/users?{query}")).await;
    assert_eq!(r.status, 200, "{query}: {}", r.text);
    r.body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u["name"].as_str().map(String::from))
        .collect()
}

/// `"<code> <params>"` of a 400.
async fn error(client: &TestClient, path: &str) -> String {
    let r = client.get(path).await;
    assert_eq!(r.status, 400, "{path}: {}", r.text);
    format!("{} {}", r.body["code"].as_str().unwrap_or_default(), r.body["params"])
}

#[tokio::test]
async fn fields_shape_the_response() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        seed(&client).await;

        let r = client.get("/api/users?fields=id,name").await;
        let keys: Vec<&str> = r.body["data"][0]
            .as_object()
            .into_iter()
            .flat_map(|o| o.keys().map(String::as_str))
            .collect();
        assert_eq!(keys, ["id", "name"], "[{}] {}", t.name, r.text);

        assert_eq!(error(&client, "/api/users?fields=email").await, r#"fields.not_allowed {"field":"email"}"#);
        assert_eq!(error(&client, "/api/users?fields=nope").await, "fields.unknown {}");
        let shown = client.get("/api/users/1?fields=email").await;
        assert_eq!(shown.body, json!({ "email": "ada@x.io" }), "[{}] fields_any", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn sort_is_explicit_and_stable() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        seed(&client).await;

        // default_sort: -age; equal ages keep primary key order; NULLs last on every backend.
        assert_eq!(names(&client, "").await, ["Ada", "Cem", "Dan", "Bob"], "[{}]", t.name);
        assert_eq!(names(&client, "sort=age").await, ["Cem", "Dan", "Ada", "Bob"], "[{}]", t.name);
        assert_eq!(names(&client, "sort=-name").await, ["Dan", "Cem", "Bob", "Ada"], "[{}]", t.name);
        assert_eq!(
            error(&client, "/api/users?sort=email").await,
            r#"sort.not_allowed {"field":"email","allowed":["name","age"]}"#
        );
        assert_eq!(error(&client, "/api/users?sort=name,-name").await, r#"sort.duplicate {"field":"name"}"#);
        t
    })
    .await;
}

#[tokio::test]
async fn q_filters_with_every_operator() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        seed(&client).await;
        let q = |filter: &str| format!("q={}", urlencode(filter));

        assert_eq!(names(&client, &q(r#"{"age.$gt":30}"#)).await, ["Ada"], "[{}]", t.name);
        assert_eq!(names(&client, &q(r#"{"age":30}"#)).await, ["Cem", "Dan"]);
        assert_eq!(names(&client, &q(r#"{"age.$not":30}"#)).await, ["Ada"], "<> skips NULL in SQL");
        assert_eq!(names(&client, &q(r#"{"age":null}"#)).await, ["Bob"]);
        assert_eq!(names(&client, &q(r#"{"age.$not":null}"#)).await, ["Ada", "Cem", "Dan"]);
        assert_eq!(names(&client, &q(r#"{"name.$like":"*a*"}"#)).await, ["Ada", "Dan"], "[{}]", t.name);
        assert_eq!(names(&client, &q(r#"{"id.$in":[1,3]}"#)).await, ["Ada", "Cem"]);
        assert_eq!(names(&client, &q(r#"{"age.$between":[29,31]}"#)).await, ["Cem", "Dan"]);
        assert_eq!(names(&client, &q(r#"[{"name":"Ada"},{"$or.name":"Bob"}]"#)).await, ["Ada", "Bob"]);
        assert_eq!(names(&client, &q(r#"{"age":30,"name":"Dan"}"#)).await, ["Dan"], "AND by default");
        let grouped = r#"[{"age":30},[{"$or.name":"Ada"},{"age.$gt":35}]]"#;
        assert_eq!(names(&client, &q(grouped)).await, ["Ada", "Cem", "Dan"], "age = 30 OR (name = Ada AND age > 35)");

        let page = client
            .get(&format!("/api/users?{}", q(r#"{"age":30}"#)))
            .await;
        assert_eq!(page.body["pagination"]["total"], 2, "[{}] COUNT sees the filter", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn bad_filters_are_400_with_a_reason() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let e = |filter: &'static str| {
            let client = &client;
            async move { error(client, &format!("/api/users?q={}", urlencode(filter))).await }
        };
        assert_eq!(e(r#"{"age":30,"$or.name":"Ada","name":"Bob"}"#).await, "filter.ambiguous {}");
        assert_eq!(
            e(r#"{"name.$gt":"A"}"#).await,
            r#"filter.operator_not_allowed {"field":"name","operator":">","allowed":["=","<>","like","not like"]}"#
        );
        assert_eq!(e(r#"{"email":"x"}"#).await, "filter.not_allowed {}");
        assert_eq!(e(r#"{"nope":1}"#).await, "filter.unknown {}");
        assert_eq!(e(r#"{"age":"old"}"#).await, r#"filter.value {"field":"age","type":"type.integer"}"#);
        assert_eq!(e(r#"{"age.$foo":1}"#).await, "filter.unknown_operator {}");
        assert_eq!(e(r#"{"age.$between":[1]}"#).await, r#"filter.between_values {"field":"age"}"#);
        assert_eq!(e(r#"{"name; DROP":1}"#).await, "filter.field_name {}");
        assert_eq!(e("[[[[[[[{}]]]]]]]").await, r#"filter.too_deep {"max":6}"#);
        assert_eq!(e("not json").await, "filter.syntax {}");
        assert_eq!(e("[]").await, "filter.empty_group {}");
        assert_eq!(t.count("users").await, 0);
        t
    })
    .await;
}

/// Error messages and params never repeat what the client sent (it could be a script, a log
/// line or someone else's secret). Every 4xx path that reads client text, with a marker in it.
#[tokio::test]
async fn no_error_repeats_what_the_client_sent() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        let m = "zq9marker";
        let paths = [
            format!("/api/users/{m}"),
            format!("/api/users?per_page={m}"),
            format!("/api/users?page=99999999999999999999&per_page=10&q={}", urlencode(&format!(r#"{{"{m}":1}}"#))),
            format!("/api/users?q={}", urlencode(&format!(r#"{{"{m}":1}}"#))),
            format!("/api/users?q={}", urlencode(&format!(r#"{{"age.${m}":1}}"#))),
            format!("/api/users?q={}", urlencode(&format!(r#"{{"age":"{m}"}}"#))),
            format!("/api/users?q={}", urlencode(&format!(r#"{{"age.$in":"{m}"}}"#))),
            format!("/api/users?q={}", urlencode(&format!("{m} not json"))),
            format!("/api/users?q={}", urlencode(&format!(r#"{{"{m}; DROP":1}}"#))),
            format!("/api/users?sort={m}"),
            format!("/api/users?fields={m}"),
            format!("/api/users?with={m}"),
            format!("/api/users/1?fields={m}"),
            format!("/api/users/1?q={}", urlencode(&format!(r#"{{"age":"{m}"}}"#))),
        ];
        for path in &paths {
            let r = client.get(path).await;
            assert!(r.status >= 400, "[{}] {path}: {}", t.name, r.status);
            assert!(r.body["code"].is_string(), "[{}] {path}: {}", t.name, r.text);
            assert!(!r.text.contains(m), "[{}] {path} echoes the value: {}", t.name, r.text);
        }
        let r = client
            .post("/api/users", serde_json::json!({ "email": m, "name": m, "age": m }))
            .await;
        assert_eq!(r.status, 400, "[{}]", t.name);
        assert!(!r.text.contains(m), "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

#[tokio::test]
async fn related_filters_join_the_has_one_table() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        seed(&client).await;
        for (title, user) in [("Ada 1", 1), ("Bob 1", 2), ("Ada 2", 1)] {
            client
                .post("/api/posts", json!({ "title": title, "user_id": user }))
                .await;
        }
        let r = client
            .get(&format!("/api/posts?q={}", urlencode(r#"{"author.name":"Ada"}"#)))
            .await;
        assert_eq!(r.status, 200, "[{}] {}", t.name, r.text);
        let titles: Vec<&str> = r.body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["title"].as_str())
            .collect();
        assert_eq!(titles, ["Ada 1", "Ada 2"], "[{}]", t.name);
        assert_eq!(r.body["pagination"]["total"], 2);
        assert_eq!(r.body["data"][0].get("author"), None, "a filter joins, it does not include");
        t
    })
    .await;
}

#[tokio::test]
async fn trashed_and_the_q_group_cannot_widen_the_base_query() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        for title in ["one", "two"] {
            client.post("/api/notes", json!({ "title": title })).await;
        }
        assert_eq!(client.delete("/api/notes/2").await.status, 204);

        // `id = 1 OR id = 2` stays inside its own parentheses: `deleted_at IS NULL AND (..)`.
        let r = client
            .get(&format!("/api/notes?q={}", urlencode(r#"[{"id":1},{"$or.id":2}]"#)))
            .await;
        assert_eq!(r.body["pagination"]["total"], 1, "[{}] {}", t.name, r.text);

        let all = client.get("/api/notes?trashed=true").await;
        assert_eq!(all.body["pagination"]["total"], 2, "[{}]", t.name);
        assert_eq!(client.get("/api/notes?trashed=no").await.body["pagination"]["total"], 1);
        assert_eq!(client.get("/api/notes/2?trashed=yes").await.status, 200, "[{}] show", t.name);
        assert_eq!(client.get("/api/notes/2").await.status, 404);
        let e = error(&client, "/api/notes/all?trashed=true").await;
        assert_eq!(e, r#"query.not_enabled {"param":"trashed"}"#);
        t
    })
    .await;
}

#[tokio::test]
async fn closed_features_and_explain() {
    each_backend(ddl, |t| async move {
        let (app, client) = app(&t);
        seed(&client).await;
        for path in ["/api/users/all?sort=name", "/api/users/all?fields=id", "/api/users/all?q={}"] {
            assert!(error(&client, path).await.starts_with("query.not_enabled "), "{path}");
        }

        let route = app.routes().into_iter().find(|r| r.method == "GET" && r.path == "/api/users").expect("route");
        let detail = |step: &str| route.steps.iter().find(|s| s.label == step).map(|s| s.detail.clone()).unwrap_or_default();
        assert_eq!(
            detail("query.parse"),
            "page, per_page fixed at 10 · fields: id, name, age · sort: name, age · q: age: =, <>, >, >=, <, <=, is null, is not null, between, not between · name: =, <>, like, not like · id: in, not in"
        );
        assert_eq!(detail("query.paginate"), "(q) · ORDER BY sort | default -age | pk · COUNT(*) + LIMIT/OFFSET");

        let r = client.get(&format!("/api/users?fields=id&sort=name&q={}", urlencode(r#"{"age":30}"#))).await;
        assert_eq!(r.steps(), route.step_labels(), "[{}]", t.name);
        t
    })
    .await;
}

/// A has_many from users back to users (a list relation on the same table).
const USERS_BY_AGE: kervan::schema::Relation = kervan::schema::Relation::has_many("same_age", users::AGE, users::AGE);

#[tokio::test]
async fn build_rejects_filters_that_cannot_work() {
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        let resource = api.resource("users", &users::TABLE);
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .filter(users::AGE, [Op::Like]) // KERVAN-E012
            .filter(users::NAME, Ops::TEXT_CI) // KERVAN-E014 x2 (SQLite)
            .filter_related(USER_POSTS, posts::TITLE, [Op::Eq]) // fine: EXISTS
            .filter_related(USERS_BY_AGE, users::NAME, [Op::Eq]) // KERVAN-E022: back to users
            .filter_related(POST_AUTHOR, users::NAME, [Op::Eq]); // KERVAN-E020: starts at posts
        resource.list_all().fields([posts::TITLE]).with_trashed();
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(
        codes,
        ["KERVAN-E010", "KERVAN-E012", "KERVAN-E013", "KERVAN-E014", "KERVAN-E014", "KERVAN-E020", "KERVAN-E022"],
        "{errors}"
    );
}

/// Percent-encodes a query value (enough for these tests).
pub(crate) fn urlencode(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[tokio::test]
async fn ilike_works_on_postgres_and_mysql() {
    each_backend(ddl, |t| async move {
        if t.name == "sqlite" {
            return t; // no ILIKE on SQLite (KERVAN-E014 at build)
        }
        let resource = |api: &mut Api<_>| {
            let resource = api.resource("users", &users::TABLE);
            resource.insert().fillable([users::EMAIL, users::NAME]);
            resource
                .paginate(PerPage { default: 10, min: 10, max: 10 })
                .filter(users::NAME, Ops::TEXT_CI);
        };
        let client = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api");
            (resource)(&mut api);
            api.build().expect("build").test_client()
        };
        seed(&client).await;
        let r = client
            .get(&format!("/api/users?q={}", urlencode(r#"{"name.$iLike":"*ADA*"}"#)))
            .await;
        assert_eq!(r.body["data"][0]["name"], "Ada", "[{}] {}", t.name, r.text);
        assert_eq!(r.body["pagination"]["total"], 1);
        let r = client
            .get(&format!("/api/users?q={}", urlencode(r#"{"name.$notILike":"*ADA*"}"#)))
            .await;
        assert_eq!(r.body["pagination"]["total"], 3, "[{}] {}", t.name, r.text);
        t
    })
    .await;
}

/// Only `*` is a wildcard: `%`, `_` and `\` in the client's text match themselves, on every
/// backend (the query says `ESCAPE '\'`).
#[tokio::test]
async fn like_characters_from_the_client_are_plain_text() {
    each_backend(ddl, |t| async move {
        let (_, client) = app(&t);
        for name in ["50% off", "500 off", "a_b", "axb", "c\\d"] {
            let email = format!("{}@x.io", name.len());
            let r = client
                .post("/api/users", json!({ "email": email, "name": name }))
                .await;
            assert_eq!(r.status, 201, "{}", r.text);
        }
        let q = |filter: &str| format!("q={}", urlencode(filter));
        assert_eq!(names(&client, &q(r#"{"name.$like":"50%*"}"#)).await, ["50% off"], "[{}]", t.name);
        assert_eq!(names(&client, &q(r#"{"name.$like":"a_b"}"#)).await, ["a_b"], "[{}]", t.name);
        assert_eq!(names(&client, &q(r#"{"name.$like":"c\\d"}"#)).await, ["c\\d"], "[{}]", t.name);
        assert_eq!(names(&client, &q(r#"{"name.$like":"5*off"}"#)).await, ["50% off", "500 off"], "[{}]", t.name);
        t
    })
    .await;
}
