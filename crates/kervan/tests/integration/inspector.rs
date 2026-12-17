//! `Api::inspector`: what an entry holds, what is masked, and the `/_inspector` routes. On every
//! backend.

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::RequestCtx;
use kervan::inspector::Inspector;
use kervan::prelude::*;
use kervan::route;
use kervan::testing::TestClient;
use serde_json::{Value, json};

type Ctx = RequestCtx<()>;

async fn boom(_ctx: Ctx) -> Result<Response, Halt> {
    tracing::warn!(target: "test", user = 7, "about to fail");
    Err(Halt::internal("disk on fire"))
}

/// The same query six times: an N+1 warning.
async fn chatty(ctx: Ctx) -> Result<Response, Halt> {
    for _ in 0..6 {
        ctx.db.count(&SelectQuery::new(&users::TABLE)).await?;
    }
    Ok(Response::text(StatusCode::OK, "ok"))
}

fn app(t: &TestDb, inspector: bool) -> TestClient {
    built(t, inspector).test_client()
}

fn built(t: &TestDb, inspector: bool) -> kervan::BuiltApp<()> {
    let mut api = Api::new(AppConfig { steps_header: true, ..AppConfig::default() }, t.db.clone(), ());
    api.prefix("/api");
    let users = api.resource("users", &users::TABLE);
    users.insert().fillable([users::EMAIL, users::NAME]);
    users.show();
    api.route(route::get("/boom")).handler(boom);
    api.route(route::get("/chatty")).handler(chatty);
    if inspector {
        api.inspector(Inspector::new().capacity(50).mask_fields(["email"]));
    }
    api.build().expect("build")
}

async fn entries(client: &TestClient, query: &str) -> Vec<Value> {
    let r = client.get(&format!("/_inspector/entries{query}")).await;
    assert_eq!(r.status, 200, "{}", r.text);
    r.body["entries"].as_array().cloned().unwrap_or_default()
}

async fn newest(client: &TestClient) -> Value {
    let list = entries(client, "?limit=1").await;
    let id = list[0]["id"].as_u64().expect("an entry");
    client.get(&format!("/_inspector/entries/{id}")).await.body
}

#[tokio::test]
async fn an_entry_holds_the_request_its_steps_and_its_sql() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true).with_header("authorization", "Bearer s3cret");
        let created = client
            .post("/api/users?token=abc&page=2", json!({ "email": "ada@x.io", "name": "Ada", "password": "hunter2" }))
            .await;
        assert_eq!(created.status, 201, "[{}] {}", t.name, created.text);

        let entry = newest(&client).await;
        assert_eq!(entry["method"], "POST");
        assert_eq!(entry["path"], "/api/users");
        assert_eq!(entry["route"], "/api/users");
        assert_eq!(entry["status"], 201);
        assert_eq!(entry["error"], Value::Null);
        assert_eq!(entry["steps"], json!(created.steps()), "[{}] the same steps as x-kervan-steps", t.name);
        let sql: Vec<&str> = entry["queries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["sql"].as_str().unwrap())
            .collect();
        assert!(sql.iter().any(|s| s.starts_with("INSERT INTO")), "[{}] {sql:?}", t.name);
        assert!(!entry.to_string().contains("ada@x.io"), "[{}] values never reach the entry", t.name);

        assert_eq!(entry["request"]["body"], json!({ "email": "[masked]", "name": "Ada", "password": "[masked]" }));
        assert_eq!(entry["request"]["query"], json!({ "token": "[masked]", "page": "2" }));
        assert!(
            entry["request"]["headers"]
                .as_array()
                .unwrap()
                .contains(&json!(["authorization", "[masked]"]))
        );
        assert!(!entry.to_string().contains("s3cret") && !entry.to_string().contains("hunter2"));
        assert_eq!(entry["response"]["body"]["name"], "Ada");
        assert_eq!(entry["response"]["body"]["email"], "[masked]");
        t
    })
    .await;
}

#[tokio::test]
async fn errors_keep_their_code_detail_and_logs() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        // Process-wide, once: `tracing` caches per call site whether anyone listens, for the whole
        // process, so a subscriber set for this thread only would miss events when tests run in
        // parallel. The layer records only inside an inspected request; other tests see nothing.
        static LOGS: std::sync::Once = std::sync::Once::new();
        LOGS.call_once(|| {
            use tracing_subscriber::layer::SubscriberExt;
            let subscriber = tracing_subscriber::registry().with(kervan::inspector::log_layer());
            let _ = tracing::subscriber::set_global_default(subscriber);
        });
        assert_eq!(client.get("/api/boom").await.status, 500);

        let entry = newest(&client).await;
        assert_eq!(entry["status"], 500);
        assert_eq!(entry["error"]["code"], "internal");
        assert_eq!(entry["error"]["detail"], "disk on fire");
        let logs = entry["logs"].as_array().unwrap();
        assert!(
            logs.contains(&json!({ "level": "warn", "target": "test", "message": "about to fail user=7" })),
            "{logs:?}"
        );

        assert_eq!(client.get("/nowhere").await.status, 404);
        let entry = newest(&client).await;
        assert_eq!((entry["status"].clone(), entry["route"].clone()), (json!(404), Value::Null));
        assert_eq!(entry["error"]["code"], "route.not_found");
        t
    })
    .await;
}

#[tokio::test]
async fn repeated_queries_are_flagged() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        client.get("/api/chatty").await;
        let warned = entries(&client, "?warned=1").await;
        assert_eq!(warned.len(), 1, "[{}]", t.name);
        let warning = warned[0]["warnings"][0].as_str().unwrap();
        assert!(warning.starts_with("same query 6 times (N+1?): SELECT COUNT"), "{warning}");
        t
    })
    .await;
}

#[tokio::test]
async fn parallel_requests_do_not_mix() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        let (a, b) = tokio::join!(client.get("/api/chatty"), client.get("/api/users/1"));
        assert_eq!((a.status, b.status), (200, 404));
        for entry in entries(&client, "").await {
            let full = client
                .get(&format!("/_inspector/entries/{}", entry["id"]))
                .await
                .body;
            let expected = if full["path"] == "/api/chatty" { 6 } else { 1 };
            assert_eq!(full["queries"].as_array().unwrap().len(), expected, "[{}] {full}", t.name);
        }
        t
    })
    .await;
}

#[tokio::test]
async fn the_routes_filter_clear_and_refuse_other_sites() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        client.get("/api/users/1").await;
        client.get("/api/boom").await;
        client.get("/api/chatty").await;
        assert_eq!(entries(&client, "").await.len(), 3, "the inspector's own requests are not recorded");
        assert_eq!(entries(&client, "?errors=1").await.len(), 2);
        assert_eq!(entries(&client, "?status=5xx").await[0]["path"], "/api/boom");
        assert_eq!(entries(&client, "?path=chat").await.len(), 1);
        let first = entries(&client, "").await[2]["id"].as_u64().unwrap();
        assert!(
            entries(&client, &format!("?before={first}"))
                .await
                .is_empty()
        );

        assert_eq!(client.get("/_inspector/entries?status=6xx").await.status, 400);
        assert_eq!(client.get("/_inspector/entries/999999").await.status, 404);
        let r = client.get("/_inspector/entries").await;
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));

        let other_site = client.with_header("sec-fetch-site", "cross-site");
        assert_eq!(other_site.get("/_inspector/entries").await.status, 403);
        assert_eq!(other_site.delete("/_inspector/entries").await.status, 403);
        let same = client.with_header("sec-fetch-site", "same-origin");
        assert_eq!(same.delete("/_inspector/entries").await.status, 204);
        assert!(entries(&client, "").await.is_empty());
        t
    })
    .await;
}

#[tokio::test]
async fn nothing_unless_asked_and_its_path_is_reserved() {
    each_backend(ddl, |t| async move {
        let client = app(&t, false);
        assert_eq!(client.get("/_inspector/entries").await.status, 404);

        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        api.route(route::get("/_inspector/mine")).handler(boom);
        api.inspector(Inspector::new());
        let codes: Vec<&str> = api
            .build()
            .err()
            .expect("an error")
            .0
            .iter()
            .map(|e| e.code)
            .collect();
        assert_eq!(codes, ["KERVAN-E062"]);
        t
    })
    .await;
}

#[tokio::test]
async fn the_panel_loads_only_its_own_files() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        let page = client.get("/_inspector").await;
        assert_eq!(page.status, 200);
        assert_eq!(page.header("content-type").as_deref(), Some("text/html; charset=utf-8"));
        let csp = page.header("content-security-policy").unwrap_or_default();
        assert!(csp.starts_with("default-src 'none'; script-src 'self';"), "{csp}");
        assert!(
            page.text
                .contains("<script src=\"/_inspector/panel.js\" defer></script>")
        );
        for outside in ["src=\"http", "href=\"http", "https://", "url(http"] {
            assert!(!page.text.contains(outside), "no outside URL in the page: {outside}");
        }

        let script = client.get("/_inspector/panel.js").await;
        assert_eq!(script.header("content-type").as_deref(), Some("text/javascript; charset=utf-8"));
        assert!(!script.text.contains("innerHTML"), "values are written as text");
        assert_eq!(client.get("/_inspector/css/panel.css").await.status, 200);
        let font = client.get("/_inspector/fonts/Geist-Variable.woff2").await;
        assert_eq!(font.header("content-type").as_deref(), Some("font/woff2"));
        assert!(csp.contains("font-src 'self'"), "{csp}");
        assert!(entries(&client, "").await.is_empty(), "the panel's files are not recorded");
        t
    })
    .await;
}

#[tokio::test]
async fn the_stream_sends_each_new_entry() {
    use futures::StreamExt;
    use tower::ServiceExt;

    each_backend(ddl, |t| async move {
        let app = built(&t, true);
        let request = axum::http::Request::get("/_inspector/stream")
            .body(axum::body::Body::empty())
            .expect("request");
        let response = app.router().oneshot(request).await.expect("stream");
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let mut frames = response.into_body().into_data_stream();

        app.test_client().get("/api/users/1").await;
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), frames.next())
            .await
            .expect("an event in time")
            .expect("a frame")
            .expect("bytes");
        let text = String::from_utf8_lossy(&frame).into_owned();
        assert!(text.starts_with("event: entry\ndata: {"), "{text}");
        assert!(text.contains("\"path\":\"/api/users/1\"") && text.contains("\"status\":404"), "{text}");
        t
    })
    .await;
}

#[tokio::test]
async fn an_entry_reads_as_text_for_an_llm() {
    each_backend(ddl, |t| async move {
        let client = app(&t, true);
        client.get("/api/boom").await;
        let id = entries(&client, "").await[0]["id"].clone();
        let r = client
            .get(&format!("/_inspector/entries/{id}?format=llm"))
            .await;
        assert_eq!(r.header("content-type").as_deref(), Some("text/plain; charset=utf-8"));
        let text = r.text;
        assert!(text.starts_with(&format!("Request #{id}: GET /api/boom -> 500 (")), "{text}");
        for part in [
            "Route: /api/boom\n",
            "## Error\ncode: internal\nmessage: Internal server error\ndetail: disk on fire\n",
            "## Route configuration (`kervan routes --explain`)\nGET /api/boom  - · custom",
            "## Steps that ran\n1. ",
            "## Request\n",
            "## Response\n",
        ] {
            assert!(text.contains(part), "[{}] missing {part:?} in\n{text}", t.name);
        }
        t
    })
    .await;
}
