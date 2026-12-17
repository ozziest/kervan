//! The HTTP layers of `src/layers.rs`: CORS, security headers, compression, request ids.

use kervan::testing::TestClient;

use crate::common::each_backend;

#[tokio::test]
async fn cors_answers_a_preflight_from_an_allowed_origin_only() {
    each_backend(|env| async move {
        let allowed = preflight(&env.client, "http://localhost:5173").await;
        assert_eq!(allowed.status, 200, "[{}]", env.backend);
        assert_eq!(allowed.header("access-control-allow-origin").as_deref(), Some("http://localhost:5173"));
        assert!(
            allowed
                .header("access-control-allow-headers")
                .is_some_and(|h| h.contains("authorization"))
        );
        assert_eq!(allowed.header("access-control-max-age").as_deref(), Some("600"));

        let other = preflight(&env.client, "https://evil.example").await;
        assert_eq!(other.header("access-control-allow-origin"), None, "[{}]", env.backend);

        let simple = env
            .client
            .with_header("origin", "https://blog.example.com")
            .get("/api/health")
            .await;
        assert_eq!(simple.header("access-control-allow-origin").as_deref(), Some("https://blog.example.com"));
        assert_eq!(simple.header("access-control-expose-headers").as_deref(), Some("x-request-id"));
    })
    .await;
}

async fn preflight(client: &TestClient, origin: &str) -> kervan::testing::TestResponse {
    client
        .with_header("origin", origin)
        .with_header("access-control-request-method", "POST")
        .with_header("access-control-request-headers", "authorization,content-type")
        .send_typed(http::Method::OPTIONS, "/api/posts", "text/plain", "")
        .await
}

#[tokio::test]
async fn every_response_carries_the_security_headers() {
    each_backend(|env| async move {
        for path in ["/api/health", "/api/nowhere"] {
            let r = env.client.get(path).await;
            assert_eq!(r.header("x-content-type-options").as_deref(), Some("nosniff"), "{path}");
            assert_eq!(r.header("x-frame-options").as_deref(), Some("DENY"), "{path}");
            assert_eq!(r.header("referrer-policy").as_deref(), Some("no-referrer"), "{path}");
            assert!(r.header("strict-transport-security").is_some(), "{path}");
            assert_eq!(
                r.header("content-security-policy").as_deref(),
                Some("default-src 'none'; frame-ancestors 'none'")
            );
        }
        // The docs UI keeps its own policy: it loads a script.
        let docs = env.client.get("/api/docs").await;
        assert_ne!(
            docs.header("content-security-policy").as_deref(),
            Some("default-src 'none'; frame-ancestors 'none'")
        );
    })
    .await;
}

#[tokio::test]
async fn a_large_answer_is_compressed_when_the_client_asks() {
    each_backend(|env| async move {
        let plain = env.client.get("/api/openapi.json").await;
        assert_eq!(plain.header("content-encoding"), None);
        let gzip = env
            .client
            .with_header("accept-encoding", "gzip")
            .get("/api/openapi.json")
            .await;
        assert_eq!(gzip.header("content-encoding").as_deref(), Some("gzip"), "[{}]", env.backend);
        assert!(gzip.text.len() < plain.text.len());
    })
    .await;
}

#[tokio::test]
async fn a_request_id_is_made_or_kept() {
    each_backend(|env| async move {
        let made = env
            .client
            .get("/api/health")
            .await
            .header("x-request-id")
            .expect("an id");
        assert_eq!(made.len(), 36, "a UUID: {made}");
        let kept = env
            .client
            .with_header("x-request-id", "trace-42")
            .get("/api/health")
            .await;
        assert_eq!(kept.header("x-request-id").as_deref(), Some("trace-42"));
    })
    .await;
}
