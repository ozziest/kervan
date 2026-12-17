//! The five MVP endpoints end to end, over HTTP, on both backends.

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, codes, each_backend, messages};
use kervan::http::Method;
use kervan::prelude::*;
use kervan::rules::{email, max, min, required};
use kervan::testing::TestClient;
use serde_json::json;

fn app(t: &TestDb) -> TestClient {
    let resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::EMAIL, users::NAME, users::AGE])
            .validation(
                Rules::new()
                    .field(users::EMAIL, [required(), email()])
                    .field(users::NAME, [required(), min(2), max(50)]),
            )
            .timestamps(users::CREATED_AT, users::UPDATED_AT);
        resource.paginate(PerPage { default: 2, min: 1, max: 5 });
        resource.show();
        resource
            .update()
            .fillable([users::NAME, users::AGE])
            .touch(users::UPDATED_AT);
        resource.delete();
    };
    let built = {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        (resource)(&mut api);
        api.build().expect("build")
    };
    built.test_client()
}

#[tokio::test]
async fn full_crud_flow() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let created = client
            .post("/api/users", json!({ "email": "ada@example.com", "name": "Ada", "age": 36, "id": 999 }))
            .await;
        assert_eq!(created.status, 201, "[{}] {}", t.name, created.text);
        let id = created.body["id"].as_i64().expect("id");
        assert_ne!(id, 999, "id is not fillable, so the client value is dropped");
        assert_eq!(created.body["name"], "Ada");
        assert_eq!(created.body["age"], 36);
        let created_at = created.body["created_at"]
            .as_str()
            .expect("created_at")
            .to_string();
        assert_eq!(created_at.len(), 27, "fixed-width UTC timestamp: {created_at}");
        assert_eq!(created.body["updated_at"], created.body["created_at"]);

        let shown = client.get(&format!("/api/users/{id}")).await;
        assert_eq!(shown.status, 200);
        assert_eq!(shown.body, created.body, "[{}] show returns what insert returned", t.name);

        let updated = client
            .put(&format!("/api/users/{id}"), json!({ "name": "Ada L.", "email": "ignored@x.io" }))
            .await;
        assert_eq!(updated.status, 200, "{}", updated.text);
        assert_eq!(updated.body["name"], "Ada L.");
        assert_eq!(updated.body["email"], "ada@example.com", "email is not fillable on update");
        assert_eq!(updated.body["created_at"], created_at.as_str());
        assert!(updated.body["updated_at"].as_str() >= Some(created_at.as_str()));

        let deleted = client.delete(&format!("/api/users/{id}")).await;
        assert_eq!(deleted.status, 204);
        assert_eq!(deleted.text, "");
        assert_eq!(client.get(&format!("/api/users/{id}")).await.status, 404);
        assert_eq!(t.count("users").await, 0);
        t
    })
    .await;
}

#[tokio::test]
async fn pagination() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        for i in 0..5 {
            let r = client
                .post("/api/users", json!({ "email": format!("u{i}@x.io"), "name": format!("User {i}") }))
                .await;
            assert_eq!(r.status, 201, "{}", r.text);
        }
        let first = client.get("/api/users").await;
        assert_eq!(first.status, 200);
        assert_eq!(
            first.body["pagination"],
            json!({ "total": 5, "lastPage": 3, "perPage": 2, "currentPage": 1, "from": 0, "to": 2, "hasNext": true })
        );
        assert_eq!(first.body["data"][0]["name"], "User 0", "ordered by primary key");

        let last = client.get("/api/users?page=3&per_page=2").await;
        assert_eq!(last.body["data"].as_array().map(Vec::len), Some(1));
        assert_eq!(last.body["pagination"]["from"], 4);
        assert_eq!(last.body["pagination"]["to"], 5);

        let beyond = client.get("/api/users?page=9").await;
        assert_eq!(beyond.status, 200);
        assert_eq!(beyond.body["data"], json!([]));

        let big = client.get("/api/users?per_page=50").await;
        assert_eq!(big.status, 400);
        assert_eq!((&big.body["code"], &big.body["params"]), (&json!("page.per_page"), &json!({ "min": 1, "max": 5 })));

        let sorted = client.get("/api/users?sort=name").await;
        assert_eq!(sorted.status, 400, "features are closed by default");
        assert_eq!(
            (&sorted.body["code"], &sorted.body["params"]),
            (&json!("query.not_enabled"), &json!({ "param": "sort" }))
        );
        t
    })
    .await;
}

#[tokio::test]
async fn validation_and_type_errors() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client
            .post("/api/users", json!({ "email": "nope", "age": "old" }))
            .await;
        assert_eq!(r.status, 400);
        assert_eq!(r.body["code"], "validation");
        assert_eq!(
            messages(&r.body),
            json!({
                "email": ["The email format is invalid."],
                "name": ["The name field is required."],
                "age": ["The age must be an integer."],
            })
        );
        assert_eq!(
            r.body["errors"]["name"][0],
            json!({ "code": "required", "params": { "field": "name" }, "message": "The name field is required." })
        );

        let r = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "x".repeat(51), "age": 3_000_000_000_i64 }))
            .await;
        assert_eq!(r.status, 400);
        assert_eq!(messages(&r.body)["age"], json!(["The age must be a 32-bit integer."]));
        assert_eq!(codes(&r.body)["name"], json!(["max.chars", "type.max_chars"]));
        assert_eq!(t.count("users").await, 0, "nothing reached the database");

        let r = client.post("/api/users", json!([1, 2])).await;
        assert_eq!((r.status, r.body["code"].as_str()), (400, Some("body.not_object")));
        let r = client
            .send_raw(Method::POST, "/api/users", "{not json")
            .await;
        assert_eq!((r.status, r.body["code"].as_str()), (400, Some("body.not_json")));
        t
    })
    .await;
}

#[tokio::test]
async fn ids_and_not_found() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = client.get("/api/users/abc").await;
        assert_eq!((r.status, r.body["code"].as_str()), (400, Some("param.unacceptable")));
        assert!(!r.body.to_string().contains("abc"), "the value is not echoed");
        let r = client.get("/api/users/42").await;
        assert_eq!(
            (r.status, &r.body),
            (404, &json!({ "code": "item.not_found", "message": "The item is not found on users.", "params": { "table": "users" } }))
        );
        assert_eq!(
            client
                .put("/api/users/42", json!({ "name": "X" }))
                .await
                .status,
            404
        );
        assert_eq!(client.delete("/api/users/42").await.status, 404);
        let r = client.get("/api/nothing").await;
        assert_eq!((r.status, r.body["code"].as_str()), (404, Some("route.not_found")));
        let r = client.send_raw(Method::PATCH, "/api/users/1", "{}").await;
        assert_eq!(r.status, 405);
        assert_eq!(r.headers.get("x-powered-by").and_then(|v| v.to_str().ok()), Some("Kervan"));
        t
    })
    .await;
}

#[tokio::test]
async fn update_with_empty_form_returns_item() {
    each_backend(ddl, |t| async move {
        let client = {
            let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
            api.prefix("/api");
            let resource = api.resource("users", &users::TABLE);
            resource.insert().fillable([users::EMAIL, users::NAME]);
            resource.update().fillable([users::NAME]);
            api.build().expect("build").test_client()
        };
        let created = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await;
        let id = created.body["id"].as_i64().unwrap_or_default();
        let r = client.put(&format!("/api/users/{id}"), json!({})).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.body, created.body);
        t
    })
    .await;
}
