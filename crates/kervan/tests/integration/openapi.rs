//! OpenAPI 3.1 and the route list, generated from the builders. On both backends.

use crate::openapi_check;

use crate::common::schema::relations::{POST_AUTHOR, POST_COMMENTS};
use crate::common::schema::{comments, ddl, posts, users};
use crate::common::{TestDb, each_backend};
use kervan::RequestCtx;
use kervan::parents::Parent;
use kervan::prelude::*;
use kervan::rules::{between, email, min, required};
use kervan::testing::TestClient;
use serde_json::{Value, json};

async fn stats(_ctx: RequestCtx<()>) -> Result<Response, Halt> {
    Ok(Response::ok(json!({})))
}

fn users_resource() -> impl FnOnce(&mut Api<()>) {
    |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource.view(View::new(&users::TABLE).hide([users::EMAIL]));
        resource
            .insert()
            .fillable([users::EMAIL, users::NAME, users::AGE])
            .validation(
                Rules::new()
                    .field(users::EMAIL, [required(), email()])
                    .field(users::NAME, [required(), min(3)])
                    .field(users::AGE, [between(18, 99)]),
            )
            .timestamps(users::CREATED_AT, users::UPDATED_AT);
        resource
            .paginate(PerPage { default: 10, min: 1, max: 50 })
            .sortable([users::NAME])
            .fields([users::ID, users::NAME])
            .filter(users::AGE, Ops::COMPARE);
        resource.show();
        resource
            .patch()
            .form(Form::new().fillable([users::NAME]).reject_unknown());
        resource.route(route::get("/stats")).handler(stats);
    }
}

fn posts_resource() -> impl FnOnce(&mut Api<()>) {
    |api: &mut Api<_>| {
        let resource = api.resource("posts", &posts::TABLE);
        resource.soft_delete(posts::DELETED_AT);
        resource
            .insert()
            .fillable([posts::TITLE, posts::USER_ID])
            .must_exist(POST_AUTHOR);
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .include(POST_AUTHOR, View::raw(&users::TABLE));
        resource
            .show()
            .include(POST_AUTHOR, View::new(&users::TABLE).hide([users::EMAIL]))
            .include_spec(
                Include::new(POST_COMMENTS, View::raw(&comments::TABLE))
                    .fields([comments::BODY])
                    .limit(20),
            );
        resource.delete();
    }
}

fn comments_resource() -> impl FnOnce(&mut Api<()>) {
    |api: &mut Api<_>| {
        let resource = api.resource("comments", &comments::TABLE);
        resource.under(
            Parent::new("posts", posts::ID)
                .param("post_id")
                .link(comments::POST_ID),
        );
        resource.insert().fillable([comments::BODY]);
        resource.list_all();
    }
}

fn app(t: &TestDb, docs: bool) -> TestClient {
    let mut app = {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.prefix("/api");
        api.languages(["en", "tr"], "en").translate(|_, _, _| None);
        (users_resource())(&mut api);
        (posts_resource())(&mut api);
        (comments_resource())(&mut api);
        api
    };
    if docs {
        app.openapi("/openapi.json")
            .openapi_base(json!({
                "info": { "title": "Test API", "version": "1.2.3" },
                "components": { "schemas": { "Error": { "description": "mine" } } },
            }))
            .routes_endpoint("/routes");
    }
    app.build().expect("build").test_client()
}

/// Follows a `$ref` into `components/schemas`.
fn deref<'a>(doc: &'a Value, schema: &'a Value) -> &'a Value {
    match schema["$ref"]
        .as_str()
        .and_then(|r| r.strip_prefix("#/components/schemas/"))
    {
        Some(name) => &doc["components"]["schemas"][name],
        None => schema,
    }
}

fn ref_name(schema: &Value) -> &str {
    schema["$ref"]
        .as_str()
        .and_then(|r| r.strip_prefix("#/components/schemas/"))
        .unwrap_or("")
}

fn param<'a>(op: &'a Value, name: &str) -> &'a Value {
    op["parameters"]
        .as_array()
        .and_then(|list| list.iter().find(|p| p["name"] == name))
        .unwrap_or(&Value::Null)
}

fn param_names(op: &Value) -> Vec<&str> {
    op["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["name"].as_str())
        .collect()
}

#[tokio::test]
async fn bodies_carry_types_rules_and_server_set_fields() {
    each_backend(ddl, |t| async move {
        let doc = app(&t, true).get("/api/openapi.json").await.body;
        assert_eq!((&doc["openapi"], &doc["info"]["title"]), (&json!("3.1.0"), &json!("Test API")), "[{}]", t.name);

        let insert = &doc["paths"]["/api/users"]["post"];
        let content = &insert["requestBody"]["content"];
        assert_eq!(ref_name(&content["application/json"]["schema"]), "users.insert.body");
        assert_eq!(content["multipart/form-data"], content["application/json"], "same fields in every body type");
        assert_eq!(content["application/x-www-form-urlencoded"], content["application/json"]);
        assert_eq!(insert["requestBody"]["required"], true, "required() rules make an empty body fail");

        let body = deref(&doc, &content["application/json"]["schema"]);
        assert_eq!(body["required"], json!(["email", "name"]));
        assert_eq!(
            body["properties"]["name"],
            json!({ "type": "string", "maxLength": 50, "minLength": 3, "description": "Rules: required, min(3)." })
        );
        assert_eq!(
            body["properties"]["age"],
            json!({ "type": ["integer", "null"], "format": "int32", "minimum": 18, "maximum": 99, "description": "Rules: between(18, 99)." })
        );
        assert_eq!(body["properties"]["email"]["format"], "email");
        assert!(body.get("additionalProperties").is_none(), "unknown keys are dropped, not refused: {body}");
        assert!(insert["description"].as_str().is_some_and(|d| d.contains("`created_at` and `updated_at` are set")));

        let patch = &doc["paths"]["/api/users/{id}"]["patch"];
        let patch_body = deref(&doc, &patch["requestBody"]["content"]["application/json"]["schema"]);
        assert!(patch_body.get("required").is_none(), "patch merges with the stored row");
        assert_eq!(patch_body["additionalProperties"], false, "reject_unknown");
        assert_eq!(patch["requestBody"]["required"], false);

        let posts_insert = &doc["paths"]["/api/posts"]["post"];
        let posts_body = deref(&doc, &posts_insert["requestBody"]["content"]["application/json"]["schema"]);
        assert_eq!(posts_body["properties"]["user_id"]["description"], "When set, must be an existing `users.id`.");

        let nested = &doc["paths"]["/api/posts/{post_id}/comments"]["post"];
        let text = nested["description"].as_str().unwrap_or("");
        assert!(text.contains("Nested under `posts/{post_id}`") && text.contains("`post_id` is taken from `{post_id}`"), "{text}");
        assert_eq!(param(nested, "post_id")["schema"], json!({ "type": "integer", "format": "int64" }));
        assert!(nested["responses"].get("404").is_some(), "a missing parent is a 404");
        for status in ["400", "413", "500"] {
            assert!(insert["responses"].get(status).is_some(), "[{}] {status}", t.name);
        }
        t
    })
    .await;
}

#[tokio::test]
async fn responses_and_query_parameters_say_exactly_what_is_allowed() {
    each_backend(ddl, |t| async move {
        let doc = app(&t, true).get("/api/openapi.json").await.body;

        let created = &doc["paths"]["/api/users"]["post"]["responses"]["201"];
        let row = &created["content"]["application/json"]["schema"];
        assert_eq!(ref_name(row), "users.without_email", "[{}]", t.name);
        let row = deref(&doc, row);
        assert_eq!(row["required"], json!(["id", "name", "age", "created_at", "updated_at"]));
        assert_eq!(row["additionalProperties"], false);
        assert!(created["headers"].get("Content-Language").is_some());

        let list = &doc["paths"]["/api/users"]["get"];
        assert_eq!(param_names(list), ["Accept-Language", "page", "per_page", "fields", "sort", "q"]);
        assert_eq!(
            param(list, "per_page")["schema"],
            json!({ "type": "integer", "minimum": 1, "maximum": 50, "default": 10 })
        );
        let fields = param(list, "fields");
        assert_eq!(fields["schema"]["items"]["enum"], json!(["id", "name", "*"]));
        assert_eq!((&fields["style"], &fields["explode"]), (&json!("form"), &json!(false)));
        assert_eq!(param(list, "sort")["schema"]["items"]["enum"], json!(["name", "-name", "+name"]));
        let q = deref(&doc, &param(list, "q")["content"]["application/json"]["schema"]);
        let keys = &q["oneOf"][0]["patternProperties"];
        assert_eq!(keys["^(\\$(or|and)\\.)?age\\.\\$gt$"], json!({ "type": "integer", "format": "int32" }));
        assert_eq!(q["oneOf"][1]["items"]["$ref"], "#/components/schemas/users.paginate.filter", "groups nest");
        let page = &list["responses"]["200"]["content"]["application/json"]["schema"];
        assert_eq!(ref_name(&page["properties"]["data"]["items"]), "users.without_email.partial", "?fields= picks");
        assert!(
            deref(&doc, &page["properties"]["data"]["items"])
                .get("required")
                .is_none()
        );
        assert_eq!(ref_name(&page["properties"]["pagination"]), "Pagination");

        let show = &doc["paths"]["/api/users/{id}"]["get"];
        assert_eq!(show["summary"], "Get a users item");
        assert_eq!(param(show, "id")["schema"], json!({ "type": "integer", "format": "int64" }));

        let posts_list = &doc["paths"]["/api/posts"]["get"];
        assert_eq!(param(posts_list, "with")["schema"]["items"]["enum"], json!(["author"]));
        assert!(
            posts_list["description"]
                .as_str()
                .is_some_and(|d| d.contains("Soft-deleted items are left out."))
        );
        let post = &doc["paths"]["/api/posts/{id}"]["get"];
        let with = param(post, "with");
        assert_eq!(with["schema"]["type"], "string", "fields in braces: not a plain list");
        assert!(
            with["description"]
                .as_str()
                .is_some_and(|d| d.contains("comments (fields: body)")),
            "{with}"
        );
        let shown = deref(&doc, &post["responses"]["200"]["content"]["application/json"]["schema"]);
        assert_eq!(ref_name(&shown["properties"]["author"]["anyOf"][0]), "users.without_email");
        assert_eq!(shown["properties"]["author"]["anyOf"][1], json!({ "type": "null" }));
        assert_eq!(ref_name(&shown["properties"]["comments"]["items"]), "comments.partial");

        let delete = &doc["paths"]["/api/posts/{id}"]["delete"];
        assert_eq!(delete["summary"], "Soft delete a posts item");
        assert_eq!(delete["responses"]["204"]["description"], "Deleted. No body.");

        let custom = &doc["paths"]["/api/users/stats"]["get"];
        assert_eq!(custom["summary"], "Custom endpoint (integration::openapi::stats)");

        let schemas = &doc["components"]["schemas"];
        assert_eq!(schemas["Error"], json!({ "description": "mine" }), "the base's names are kept");
        assert_eq!(schemas["Error_2"]["required"], json!(["code", "message", "params"]));
        assert!(schemas.get("ValidationErrors").is_some());

        let mut ids: Vec<&str> = doc["paths"]
            .as_object()
            .into_iter()
            .flat_map(|p| p.values())
            .flat_map(|ops| ops.as_object().into_iter().flat_map(|o| o.values()))
            .filter_map(|op| op["operationId"].as_str())
            .collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "operation ids are unique");
        t
    })
    .await;
}

#[tokio::test]
async fn the_route_list_and_nothing_unless_asked() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        let routes = client.get("/api/routes").await.body;
        assert!(
            routes
                .as_array()
                .is_some_and(|r| r.contains(&json!("GET /api/users"))),
            "{routes}"
        );
        assert!(
            routes
                .as_array()
                .is_some_and(|r| r.contains(&json!("GET /api/openapi.json")))
        );

        let client = app(&t, false);
        assert_eq!(client.get("/api/openapi.json").await.status, 404, "[{}]", t.name);
        assert_eq!(client.get("/api/routes").await.status, 404);
        t
    })
    .await;
}

#[tokio::test]
async fn the_document_is_valid_openapi_3_1() {
    each_backend(ddl, |t| async move {
        let doc = app(&t, true).get("/api/openapi.json").await.body;
        let errors = openapi_check::openapi_errors(&doc);
        assert!(errors.is_empty(), "[{}] {errors:#?}", t.name);

        let mut broken = doc.clone();
        broken["paths"]["/api/users"]["get"]["responses"]["200"] = json!({ "content": {} });
        assert!(
            !openapi_check::openapi_errors(&broken).is_empty(),
            "the check can fail: a response needs a description"
        );
        t
    })
    .await;
}

/// A body is valid by the document exactly when the server takes it (the reference check,
/// which needs the database, aside).
#[tokio::test]
async fn bodies_the_document_allows_are_the_bodies_the_server_takes() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        let doc = client.get("/api/openapi.json").await.body;
        let email = "ada@example.com";
        let cases = [
            ("POST", "/api/users", "/api/users", json!({ "email": email, "name": "Ada", "age": 30 })),
            ("POST", "/api/users", "/api/users", json!({ "email": email, "name": "Ada", "age": null })),
            ("POST", "/api/users", "/api/users", json!({ "email": email, "name": "Ada", "is_admin": true })),
            ("POST", "/api/users", "/api/users", json!({ "email": "nope", "name": "Ada" })),
            ("POST", "/api/users", "/api/users", json!({ "email": email, "name": "Al" })),
            ("POST", "/api/users", "/api/users", json!({ "email": email, "name": "Ada", "age": 12 })),
            ("POST", "/api/users", "/api/users", json!({ "email": email, "name": "Ada", "age": 30.5 })),
            ("POST", "/api/users", "/api/users", json!({ "email": email, "name": "x".repeat(51) })),
            ("POST", "/api/users", "/api/users", json!({ "email": email })),
            ("POST", "/api/users", "/api/users", json!({})),
            ("PATCH", "/api/users/{id}", "/api/users/1", json!({ "name": "Bob" })),
            ("PATCH", "/api/users/{id}", "/api/users/1", json!({ "name": "Bob", "age": 3 })),
            ("PATCH", "/api/users/{id}", "/api/users/1", json!({ "name": null })),
            ("POST", "/api/posts", "/api/posts", json!({ "title": "Hello", "user_id": 1 })),
            ("POST", "/api/posts", "/api/posts", json!({ "title": "Hello", "user_id": "1" })),
            ("POST", "/api/posts", "/api/posts", json!({ "title": null })),
        ];
        for (method, template, path, body) in cases {
            let misfits = openapi_check::misfits(&doc, openapi_check::body_schema(&doc, method, template), &body);
            let r = call(&client, method, path, Some(body.clone())).await;
            assert_eq!(
                misfits.is_empty(),
                r.status < 400,
                "[{}] {method} {path} {body}: document says {misfits:?}, server says {} {}",
                t.name,
                r.status,
                r.text
            );
            check_response(&doc, method, template, r.status, &r.body, t.name);
        }
        t
    })
    .await;
}

/// A query parameter is valid by the document exactly when the server takes it.
#[tokio::test]
async fn parameters_the_document_allows_are_the_parameters_the_server_takes() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        let doc = client.get("/api/openapi.json").await.body;
        client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada", "age": 30 }))
            .await;
        client
            .post("/api/posts", json!({ "title": "Hi", "user_id": 1 }))
            .await;
        let cases = [
            ("/api/users", "sort", "name"),
            ("/api/users", "sort", "-name"),
            ("/api/users", "sort", "age"),
            ("/api/users", "sort", "name,-name"),
            ("/api/users", "sort", "+name"),
            ("/api/users", "fields", "id,name"),
            ("/api/users", "fields", "email"),
            ("/api/users", "fields", "*"),
            ("/api/users", "fields", "id,*"),
            ("/api/users", "per_page", "50"),
            ("/api/users", "per_page", "51"),
            ("/api/users", "per_page", "0"),
            ("/api/users", "q", r#"{"age.$gt":18}"#),
            ("/api/users", "q", r#"[{"age":30},{"$or.age.$lt":20}]"#),
            ("/api/users", "q", r#"{"age.$like":"3*"}"#),
            ("/api/users", "q", r#"{"name":"Ada"}"#),
            ("/api/users", "q", r#"{"age":"30"}"#),
            ("/api/users", "q", r#"{"age":null}"#),
            ("/api/users", "trashed", "true"),
            ("/api/posts", "with", "author"),
            ("/api/posts", "with", "comments"),
            ("/api/posts", "with", "author,author"),
            ("/api/posts/{id}", "with", "comments{body}"),
            ("/api/posts/{id}", "with", "comments{id}"),
            ("/api/posts/{id}", "with", "author, comments{ body }"),
            ("/api/posts/{id}", "with", "comments{body|nope}"),
            ("/api/posts/{id}", "with", "author{name}"),
            ("/api/posts/{id}", "with", "comments{body"),
        ];
        for (path, name, raw) in cases {
            let fits = openapi_check::param_fits(&doc, "GET", path, name, raw);
            let query: String = url_encode(raw);
            let r = client
                .get(&format!("{}?{name}={query}", path.replace("{id}", "1")))
                .await;
            assert_eq!(fits, r.status < 400, "[{}] {path}?{name}={raw}: server says {} {}", t.name, r.status, r.text);
            check_response(&doc, "GET", path, r.status, &r.body, t.name);
        }
        t
    })
    .await;
}

/// Every response the server sends is documented, and fits its schema.
#[tokio::test]
async fn responses_fit_the_document() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        let doc = client.get("/api/openapi.json").await.body;
        let r = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await;
        check_response(&doc, "POST", "/api/users", r.status, &r.body, t.name);
        let calls = [
            ("GET", "/api/users", "/api/users"),
            ("GET", "/api/users/{id}", "/api/users/1"),
            ("GET", "/api/users/{id}", "/api/users/999"),
            ("GET", "/api/users/{id}", "/api/users/abc"),
            ("POST", "/api/posts", "/api/posts"),
            ("GET", "/api/posts/{id}", "/api/posts/1?with=author,comments{body}"),
            ("GET", "/api/posts", "/api/posts?with=author"),
            ("POST", "/api/posts/{post_id}/comments", "/api/posts/1/comments"),
            ("POST", "/api/posts/{post_id}/comments", "/api/posts/999/comments"),
            ("GET", "/api/posts/{post_id}/comments/all", "/api/posts/1/comments/all"),
            ("DELETE", "/api/posts/{id}", "/api/posts/1"),
            ("GET", "/api/posts/{id}", "/api/posts/1"),
        ];
        for (method, template, path) in calls {
            let body = match (method, template) {
                ("POST", "/api/posts") => Some(json!({ "title": "Hi", "user_id": 1 })),
                ("POST", _) => Some(json!({ "body": "Nice" })),
                _ => None,
            };
            let r = call(&client, method, path, body).await;
            check_response(&doc, method, template, r.status, &r.body, t.name);
        }
        t
    })
    .await;
}

fn check_response(doc: &Value, method: &str, template: &str, status: u16, body: &Value, backend: &str) {
    let schema = openapi_check::response_schema(doc, method, template, status)
        .unwrap_or_else(|| panic!("[{backend}] {method} {template}: status {status} is not documented ({body})"));
    if schema.is_null() {
        return; // no body (204)
    }
    let misfits = openapi_check::misfits(doc, schema, body);
    assert!(misfits.is_empty(), "[{backend}] {method} {template} {status}: {misfits:?}\n{body}");
}

async fn call(client: &TestClient, method: &str, path: &str, body: Option<Value>) -> kervan::testing::TestResponse {
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let method = kervan::http::Method::from_bytes(method.as_bytes()).unwrap_or(kervan::http::Method::GET);
    client.send_raw(method, path, body).await
}

fn url_encode(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b',' => (b as char).to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}
