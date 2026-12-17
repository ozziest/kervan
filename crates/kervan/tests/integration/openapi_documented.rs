//! Documentation written by hand: `DocumentedMiddleware`, `RouteDocument`, `Shape` and
//! `View::document_field`. On both backends.

use crate::openapi_check;

use std::time::Duration;

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::RequestCtx;
use kervan::prelude::*;
use kervan::rate_limit::{KeyBy, RateLimit};
use kervan::schema::ColumnType;
use serde_json::json;

struct State {
    signups: RateLimit,
}

async fn require_token(ctx: RequestCtx<State>) -> HookResult<RequestCtx<State>> {
    if ctx.req.bearer_token() != Some("secret") {
        return Err(ApiError::unauthorized("auth.required", "Unauthorized").into());
    }
    Ok(ctx)
}

async fn limit_signups(ctx: RequestCtx<State>) -> HookResult<RequestCtx<State>> {
    ctx.state.signups.check(&ctx.req).await?;
    Ok(ctx)
}

fn admin() -> DocumentedMiddleware<State> {
    DocumentedMiddleware::new(require_token)
        .security(SecurityScheme::bearer("adminToken").description("The admin token."))
        .responds(401, "The admin token is missing or wrong.")
}

fn signup_limit() -> DocumentedMiddleware<State> {
    DocumentedMiddleware::new(limit_signups).rate_limited()
}

fn add_greeting(mut record: Record, _req: &Request) -> Result<Record, Halt> {
    let name = record.require_str(users::NAME)?.to_string();
    record.set_extra("greeting", format!("Hi {name}"));
    Ok(record)
}

fn public_user() -> View {
    View::new(&users::TABLE)
        .hide([users::EMAIL])
        .map(add_greeting)
        .document_field("greeting", ColumnType::Text)
}

async fn stats(ctx: RequestCtx<State>) -> Result<Response, Halt> {
    match ctx.req.param("day") {
        Some("1") => Ok(Response::ok(json!({ "day": 1, "signups": 2 }))),
        _ => Err(ApiError::not_found("stats.not_found", "No stats for that day.").into()),
    }
}

async fn secret(_ctx: RequestCtx<State>) -> Result<Response, Halt> {
    Ok(Response::ok(json!({})))
}

fn app(t: &TestDb) -> kervan::BuiltApp<State> {
    let state = State { signups: RateLimit::new("signup", 1, Duration::from_secs(60)).key(KeyBy::Header("x-client")) };
    let resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource.view(public_user());
        resource
            .insert()
            .middleware(signup_limit())
            .fillable([users::EMAIL, users::NAME]);
        resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        resource.delete().middleware(admin());
    };
    let stats_doc = RouteDocument::new("Sign-up counts of one day")
        .description("Counted at midnight.")
        .path_param("day", Shape::json(json!({ "type": "integer", "minimum": 1 })))
        .query("verbose", "More detail.", Shape::json(json!({ "type": "boolean" })))
        .response(
            200,
            "The counts.",
            Shape::json(json!({
                "type": "object",
                "properties": { "day": { "type": "integer" }, "signups": { "type": "integer" } },
                "required": ["day", "signups"],
            })),
        )
        .response(404, "No stats for that day.", Shape::error());
    {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), state);
        api.prefix("/api");
        (resource)(&mut api);
        api.route(route::get("/stats/{day}"))
            .handler(stats)
            .doc(stats_doc);
        api.route(route::get("/secret"))
            .middleware(admin())
            .handler(secret);
        api.openapi("/openapi.json");
        api.build().expect("build")
    }
}

#[tokio::test]
async fn documented_middlewares_add_security_and_their_responses() {
    each_backend(ddl, |t| async move {
        let doc = app(&t).test_client().get("/api/openapi.json").await.body;
        assert_eq!(
            doc["components"]["securitySchemes"]["adminToken"],
            json!({ "type": "http", "scheme": "bearer", "description": "The admin token." }),
            "[{}]",
            t.name
        );
        let delete = openapi_check::operation(&doc, "DELETE", "/api/users/{id}");
        assert_eq!(delete["security"], json!([{ "adminToken": [] }]));
        assert_eq!(delete["responses"]["401"]["description"], "The admin token is missing or wrong.");

        let insert = openapi_check::operation(&doc, "POST", "/api/users");
        assert!(insert.get("security").is_none(), "the rate limit is not authentication");
        let limited = &insert["responses"]["429"];
        for header in ["retry-after", "x-ratelimit-limit", "x-ratelimit-remaining"] {
            assert!(limited["headers"].get(header).is_some(), "[{}] {header}: {limited}", t.name);
        }

        let secret = openapi_check::operation(&doc, "GET", "/api/secret");
        assert_eq!(secret["security"], json!([{ "adminToken": [] }]), "also on custom routes");
        assert!(secret["responses"].get("default").is_some(), "undocumented handler");
        t
    })
    .await;
}

#[tokio::test]
async fn route_documents_and_documented_fields_appear() {
    each_backend(ddl, |t| async move {
        let doc = app(&t).test_client().get("/api/openapi.json").await.body;
        let stats = openapi_check::operation(&doc, "GET", "/api/stats/{day}");
        assert_eq!(
            (&stats["summary"], &stats["description"]),
            (&json!("Sign-up counts of one day"), &json!("Counted at midnight."))
        );
        let day = stats["parameters"]
            .as_array()
            .and_then(|p| p.iter().find(|p| p["name"] == "day"))
            .cloned();
        assert_eq!(day.map(|p| p["schema"].clone()), Some(json!({ "type": "integer", "minimum": 1 })), "[{}]", t.name);
        assert!(
            stats["parameters"]
                .as_array()
                .is_some_and(|p| p.iter().any(|p| p["name"] == "verbose"))
        );
        assert_eq!(
            stats["responses"]["404"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/Error"
        );

        let list = openapi_check::operation(&doc, "GET", "/api/users");
        let row = &list["responses"]["200"]["content"]["application/json"]["schema"]["properties"]["data"]["items"];
        let row = &doc["components"]["schemas"][row["$ref"]
            .as_str()
            .unwrap_or("")
            .trim_start_matches("#/components/schemas/")];
        assert_eq!(row["properties"]["greeting"]["type"], "string", "[{}] {row}", t.name);
        assert!(row["properties"].get("email").is_none());

        let errors = openapi_check::openapi_errors(&doc);
        assert!(errors.is_empty(), "[{}] {errors:#?}", t.name);
        t
    })
    .await;
}

/// What the middlewares and handlers send fits what the document says.
#[tokio::test]
async fn responses_fit_the_written_documentation() {
    each_backend(ddl, |t| async move {
        let built = app(&t);
        let client = built.test_client();
        let doc = client.get("/api/openapi.json").await.body;
        let ada = client.with_header("x-client", "ada");
        let calls: Vec<(&str, &str, kervan::testing::TestResponse)> = vec![
            (
                "POST",
                "/api/users",
                ada.post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
                    .await,
            ),
            (
                "POST",
                "/api/users",
                ada.post("/api/users", json!({ "email": "b@b.co", "name": "Bo" }))
                    .await,
            ),
            ("GET", "/api/users", client.get("/api/users").await),
            ("DELETE", "/api/users/{id}", client.delete("/api/users/1").await),
            (
                "DELETE",
                "/api/users/{id}",
                client
                    .with_header("authorization", "Bearer secret")
                    .delete("/api/users/1")
                    .await,
            ),
            ("GET", "/api/stats/{day}", client.get("/api/stats/1").await),
            ("GET", "/api/stats/{day}", client.get("/api/stats/2").await),
            ("GET", "/api/secret", client.get("/api/secret").await),
        ];
        let statuses: Vec<u16> = calls.iter().map(|(_, _, r)| r.status).collect();
        assert_eq!(statuses, [201, 429, 200, 401, 204, 200, 404, 401], "[{}]", t.name);
        for (method, template, r) in &calls {
            let schema = openapi_check::response_schema(&doc, method, template, r.status)
                .unwrap_or_else(|| panic!("[{}] {method} {template}: {} is not documented", t.name, r.status));
            if !schema.is_null() {
                let misfits = openapi_check::misfits(&doc, schema, &r.body);
                assert!(misfits.is_empty(), "[{}] {method} {template} {}: {misfits:?} {}", t.name, r.status, r.text);
            }
            let documented =
                &openapi_check::operation(&doc, method, template)["responses"][r.status.to_string()]["headers"];
            for name in documented.as_object().into_iter().flat_map(|h| h.keys()) {
                if name != "Content-Language" {
                    assert!(
                        r.header(name).is_some(),
                        "[{}] {method} {template}: header {name} is documented, not sent",
                        t.name
                    );
                }
            }
        }

        // The wrapped function keeps its name in `--explain`.
        let explained = built
            .explain("DELETE", "/api/users/{id}")
            .unwrap_or_default();
        assert!(explained.contains("require_token"), "{explained}");
        t
    })
    .await;
}

#[tokio::test]
async fn build_rejects_documentation_that_does_not_fit() {
    let other = DocumentedMiddleware::<()>::new(|ctx: RequestCtx<()>| async move { Ok(ctx) })
        .security(SecurityScheme::basic("adminToken"));
    let bearer = DocumentedMiddleware::<()>::new(|ctx: RequestCtx<()>| async move { Ok(ctx) })
        .security(SecurityScheme::bearer("adminToken"));
    let resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource.view(
            View::new(&users::TABLE)
                .document_field("name", ColumnType::Text)
                .document_field("x", ColumnType::Text)
                .document_field("x", ColumnType::Text),
        );
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .middleware(other);
        resource.show().middleware(bearer);
    };
    let documented = |api: &mut Api<()>, doc: RouteDocument| {
        api.route(route::get("/a/{id}"))
            .handler(|_ctx: RequestCtx<()>| async { Ok(Response::ok(json!({}))) })
            .doc(doc);
    };
    let errors = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api");
        (resource)(&mut api);
        documented(
            &mut api,
            RouteDocument::new("A")
                .path_param("nope", Shape::json(json!({})))
                .response(700, "?", Shape::empty())
                .response(200, "ok", Shape::empty())
                .response(200, "again", Shape::empty()),
        );
        api.build().err().expect("build must fail")
    };
    let mut codes = errors.codes();
    codes.sort_unstable();
    // The resource view is checked for each endpoint that shows it (paginate and show).
    let expected = [
        "KERVAN-E032",
        "KERVAN-E033",
        "KERVAN-E033",
        "KERVAN-E033",
        "KERVAN-E034",
        "KERVAN-E034",
        "KERVAN-E034",
        "KERVAN-E034",
    ];
    assert_eq!(codes, expected, "{errors}");
    let text = errors.to_string();
    assert!(text.contains("security scheme `adminToken` has more than one definition"), "{text}");
    assert!(text.contains("`name` is a column of users"), "{text}");
    assert!(text.contains("`nope` is not a parameter of /api/a/{id}"), "{text}");
}
