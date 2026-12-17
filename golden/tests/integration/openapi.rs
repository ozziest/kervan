//! The OpenAPI document of the golden app: valid OpenAPI 3.1, and equal to `openapi.json`, so a
//! change to it shows up in review as a diff of that file.
//!
//! After an intended change: `KERVAN_UPDATE_SNAPSHOT=1 cargo test -p golden --test integration openapi::`.

use crate::openapi_check;

use crate::common::each_backend;
use serde_json::Value;

const SNAPSHOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/openapi.json");

#[tokio::test]
async fn the_document_is_valid_and_matches_the_snapshot() {
    each_backend(|env| async move {
        let doc = env.client.get("/api/openapi.json").await.body;
        let errors = openapi_check::openapi_errors(&doc);
        assert!(errors.is_empty(), "[{}] {errors:#?}", env.backend);

        let pretty = serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n";
        if std::env::var("KERVAN_UPDATE_SNAPSHOT").is_ok_and(|v| v == "1") {
            std::fs::write(SNAPSHOT, &pretty).unwrap_or_else(|e| panic!("cannot write {SNAPSHOT}: {e}"));
        }
        let stored: Value = std::fs::read_to_string(SNAPSHOT)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| panic!("{SNAPSHOT} is missing; create it with KERVAN_UPDATE_SNAPSHOT=1"));
        assert!(
            stored == doc,
            "[{}] the document changed. If that is intended: KERVAN_UPDATE_SNAPSHOT=1 cargo test -p golden --test integration openapi::, then review the diff of golden/openapi.json",
            env.backend
        );
    })
    .await;
}

#[tokio::test]
async fn the_docs_page_shows_the_document() {
    each_backend(|env| async move {
        let r = env.client.get("/api/docs").await;
        assert_eq!(r.status, 200, "[{}]", env.backend);
        assert!(
            r.text.contains("data-openapi=\"/api/openapi.json\"") && r.text.contains("<title>Golden blog API</title>")
        );
    })
    .await;
}

/// Responses fit the document, the parts written by hand included: the `display_name` the
/// view's map adds, the admin middleware's 401, the documented health route.
#[tokio::test]
async fn responses_fit_the_document() {
    each_backend(|env| async move {
        let doc = env.client.get("/api/openapi.json").await.body;
        let created = env
            .client
            .post("/api/users", kervan::serde_json::json!({ "name": "Ada", "email": "ada@example.com" }))
            .await;
        let calls = [
            ("POST", "/api/users", created),
            ("GET", "/api/users", env.client.get("/api/users").await),
            ("DELETE", "/api/users/{id}", env.client.delete("/api/users/1").await),
            ("GET", "/api/health", env.client.get("/api/health").await),
        ];
        let statuses: Vec<u16> = calls.iter().map(|(_, _, r)| r.status).collect();
        assert_eq!(statuses, [201, 200, 401, 200], "[{}]", env.backend);
        for (method, template, r) in &calls {
            let schema = openapi_check::response_schema(&doc, method, template, r.status)
                .unwrap_or_else(|| panic!("[{}] {method} {template}: {} is not documented", env.backend, r.status));
            let misfits = openapi_check::misfits(&doc, schema, &r.body);
            assert!(misfits.is_empty(), "[{}] {method} {template}: {misfits:?} {}", env.backend, r.text);
        }
        let list = openapi_check::response_schema(&doc, "GET", "/api/users", 200)
            .cloned()
            .unwrap_or_default();
        let row = &list["properties"]["data"]["items"]["$ref"];
        let name = row
            .as_str()
            .unwrap_or("")
            .trim_start_matches("#/components/schemas/");
        assert_eq!(doc["components"]["schemas"][name]["properties"]["display_name"]["type"], "string");
    })
    .await;
}

#[tokio::test]
async fn the_openapi_document_lists_the_api() {
    each_backend(|env| async move {
        let doc = env.client.get("/api/openapi.json").await.body;
        assert_eq!(doc["info"]["title"], "Golden blog API", "[{}]", env.backend);
        let list = &doc["paths"]["/api/users"]["get"]["responses"]["200"]["content"]["application/json"]["schema"];
        assert!(
            list["properties"]["data"]["items"]["properties"]
                .get("email")
                .is_none(),
            "the list view hides email"
        );
    })
    .await;
}
